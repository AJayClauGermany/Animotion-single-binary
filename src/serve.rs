//! `animotion dev`: builds decks on request and reloads the browser when a source changes.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::bundle::{self, Options};
use crate::deck::{self, Deck, Extras};
use crate::plugin::Target;

/// The bundler needs a multi-threaded runtime.
pub fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread().enable_all().build()?)
}

/// A watch on the directories of some decks. It ends when dropped.
pub struct Changes {
    events: Receiver<()>,
    _watcher: RecommendedWatcher,
}

impl Changes {
    /// Blocks until a source changes. An editor can write a file in several steps, so this also
    /// waits for a short quiet spell.
    pub fn wait(&self) {
        if self.events.recv().is_err() {
            return;
        }
        while self.events.recv_timeout(Duration::from_millis(60)) != Err(RecvTimeoutError::Timeout)
        {
        }
    }
}

/// Watches the directory of each input, but not `out` inside it, nor what is hidden or installed.
pub fn watch(inputs: &[PathBuf], out: Option<&Path>) -> Result<Changes> {
    let mut roots = Vec::new();
    for input in inputs {
        let path = deck::canonical(input)?;
        let dir = if path.is_dir() { path } else { path.parent().context("no parent")?.to_owned() };
        if !roots.contains(&dir) {
            roots.push(dir);
        }
    }
    let out = match out {
        Some(out) => {
            std::fs::create_dir_all(out)?;
            Some(deck::canonical(out)?).filter(|out| !roots.contains(out))
        }
        None => None,
    };

    let (sender, events) = channel();
    let watched = roots.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else { return };
        let relevant = |path: &PathBuf| {
            let below =
                watched.iter().find_map(|root| path.strip_prefix(root).ok()).unwrap_or(path);
            let ignored = |name: &str| name.starts_with('.') || name == "node_modules";
            !out.as_ref().is_some_and(|out| path.starts_with(out))
                && !below.components().any(
                    |c| matches!(c, Component::Normal(name) if ignored(&name.to_string_lossy())),
                )
        };
        // Reading a file is an event too, and a build reads all of them.
        if !matches!(event.kind, EventKind::Access(_)) && event.paths.iter().any(relevant) {
            let _ = sender.send(());
        }
    })?;
    for root in &roots {
        watcher.watch(root, RecursiveMode::Recursive)?;
    }
    Ok(Changes { events, _watcher: watcher })
}

struct Server {
    inputs: Vec<PathBuf>,
    options: Options,
    runtime: tokio::runtime::Runtime,
    /// Counts the changes. A page reloads when the version it was built from is over.
    version: Mutex<u64>,
    changed: Condvar,
    /// Finished builds of the current version, by path.
    built: Mutex<(u64, HashMap<String, Arc<Response>>)>,
}

struct Response {
    status: &'static str,
    content_type: &'static str,
    body: String,
}

impl Response {
    fn html(status: &'static str, body: String) -> Self {
        Self { status, content_type: "text/html; charset=utf-8", body }
    }
}

pub fn serve(inputs: Vec<PathBuf>, extras: Extras, port: u16) -> Result<()> {
    let decks = deck::find(&inputs)?;
    // Local only: the server is for one person, and builds whatever is asked of it.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .with_context(|| format!("cannot use port {port} (choose one with --port)"))?;
    let address = format!("http://localhost:{}", listener.local_addr()?.port());
    let changes = watch(&inputs, None)?;
    let server = Arc::new(Server {
        inputs,
        options: Options { extras, minify: false, dev: true },
        runtime: runtime()?,
        version: Mutex::new(0),
        changed: Condvar::new(),
        built: Mutex::default(),
    });

    println!("animotion dev\n");
    match &decks[..] {
        [deck] => println!("  {address}/{}", deck.name),
        _ => println!("  {address}"),
    }
    println!("\nPress Ctrl+C to stop.");

    let watching = Arc::clone(&server);
    std::thread::spawn(move || {
        loop {
            changes.wait();
            *watching.version.lock().unwrap() += 1;
            watching.changed.notify_all();
        }
    });
    for stream in listener.incoming().flatten() {
        let server = Arc::clone(&server);
        // A browser that goes away in the middle of a response is no news.
        std::thread::spawn(move || server.handle(stream).ok());
    }
    Ok(())
}

impl Server {
    fn handle(&self, mut stream: TcpStream) -> std::io::Result<()> {
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut request = String::new();
        reader.read_line(&mut request)?;
        let mut header = String::new();
        while reader.read_line(&mut header)? > 2 {
            header.clear();
        }
        let target = request.split(' ').nth(1).unwrap_or("/");
        let path = target.split('?').next().unwrap_or(target);
        if path == "/@events" {
            return self.events(stream);
        }

        let response = self.respond(path);
        let Response { status, content_type, body } = &*response;
        write!(
            stream,
            "HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\n\
             cache-control: no-store\r\nconnection: close\r\n\r\n",
            body.len()
        )?;
        stream.write_all(body.as_bytes())
    }

    /// Server-sent events: one for each version after the one the page was built from.
    fn events(&self, mut stream: TcpStream) -> std::io::Result<()> {
        let mut seen = *self.version.lock().unwrap();
        stream.write_all(
            b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-store\r\n\r\n",
        )?;
        loop {
            let version = self.version.lock().unwrap();
            // Wakes up now and then to notice, by writing, that the page is gone.
            let (version, _) = self
                .changed
                .wait_timeout_while(version, Duration::from_secs(15), |now| *now == seen)
                .unwrap();
            let changed = *version != seen;
            seen = *version;
            drop(version);
            stream.write_all(if changed { b"data: reload\n\n" } else { b": still here\n\n" })?;
        }
    }

    fn respond(&self, path: &str) -> Arc<Response> {
        let version = *self.version.lock().unwrap();
        // Held during the build, so that two requests for a deck build it once.
        let mut built = self.built.lock().unwrap();
        if built.0 != version {
            *built = (version, HashMap::new());
        }
        if let Some(response) = built.1.get(path) {
            return Arc::clone(response);
        }
        let response = Arc::new(self.render(path));
        built.1.insert(path.to_owned(), Arc::clone(&response));
        response
    }

    fn render(&self, path: &str) -> Response {
        let decks = match deck::find(&self.inputs) {
            Ok(decks) => decks,
            Err(error) => return error_page(&format!("{error:#}")),
        };
        if path == "/" {
            return Response::html("200 OK", index(&decks));
        }
        let name = path.trim_start_matches('/');
        let (name, extension) = name.split_once('.').unwrap_or((name, ""));
        let Some(deck) = decks.iter().find(|deck| deck.name == name) else {
            return Response::html("404 Not Found", with_reload("<p>There is no such deck."));
        };
        let target = match extension {
            "" => return Response::html("200 OK", article(deck)),
            "html" => Target::Page,
            "js" => Target::Component,
            _ => return Response::html("404 Not Found", with_reload("<p>There is no such file.")),
        };

        let result = self.runtime.block_on(bundle::build(deck, target, &self.options));
        for warning in result.iter().flat_map(|built| &built.warnings) {
            eprintln!("warning: {warning}");
        }
        match (result, target) {
            (Ok(built), Target::Page) => Response::html("200 OK", with_reload(&built.code)),
            (Ok(built), Target::Component) => Response {
                status: "200 OK",
                content_type: "text/javascript; charset=utf-8",
                body: built.code,
            },
            (Err(error), target) => {
                let error = format!("{error:#}");
                eprintln!("error: {error}\n");
                match target {
                    Target::Page => error_page(&error),
                    Target::Component => Response {
                        status: "200 OK",
                        content_type: "text/javascript; charset=utf-8",
                        body: format!(
                            "const pre = document.createElement('pre');\npre.textContent = {};\n\
                             document.querySelector({:?})?.append(pre);",
                            serde_json::to_string(&error).unwrap_or_default(),
                            deck.tag()
                        ),
                    },
                }
            }
        }
    }
}

const RELOAD: &str =
    "<script>new EventSource('/@events').onmessage = () => location.reload();</script>";

fn with_reload(html: &str) -> String {
    match html.split_once("<body>") {
        Some((head, body)) => format!("{head}<body>{RELOAD}{body}"),
        None => format!("<!doctype html><meta charset=\"utf-8\"><body>{RELOAD}{html}"),
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn error_page(error: &str) -> Response {
    let style = "font: 15px/1.5 ui-monospace, monospace; padding: 2rem; white-space: pre-wrap; \
                 color: #ffb4a9; background: #1c1b1f; margin: 0; min-height: 100vh";
    // Still a page that loads, so that it reloads once the error is gone.
    Response::html(
        "200 OK",
        with_reload(&format!("<pre style=\"{style}\">{}</pre>", escape(error))),
    )
}

fn index(decks: &[Deck]) -> String {
    let items: String = decks
        .iter()
        .map(|Deck { name, .. }| {
            format!("<li><a href=\"/{name}\">{name}</a> (<a href=\"/{name}.html\">full page</a>)")
        })
        .collect();
    let page = include_str!("../runtime/template/index.html");
    with_reload(&page.replace("{{items}}", &items))
}

/// A stand-in for the site, with styles of its own, that embeds the deck both ways.
fn article(deck: &Deck) -> String {
    let page = include_str!("../runtime/template/article.html");
    with_reload(&page.replace("{{name}}", &deck.name).replace("{{tag}}", &deck.tag()))
}
