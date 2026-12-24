//! Runs built decks in Chrome, both ways of embedding them, on a page with styles of its own.
//!
//! Uses `$CHROME`, or a Chrome in a usual place. Without one the test says so and passes, unless
//! `$CI` is set.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

fn chrome() -> Option<PathBuf> {
    let known = [
        "/opt/pw-browsers/chromium",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
    ];
    let found = std::env::var_os("CHROME")
        .map(PathBuf::from)
        .or_else(|| known.iter().map(PathBuf::from).find(|path| path.is_file()));
    assert!(found.is_some() || std::env::var_os("CI").is_none(), "no Chrome to test in");
    found
}

/// Loads a page made of `body`, with the built decks in it, and runs `script`, which reports with
/// `check(name, ok)`. Every check has to pass, and there has to be one.
fn run(decks: &[&str], format: &str, body: &str, script: &str) {
    let Some(chrome) = chrome() else {
        eprintln!("skipped: no Chrome found, set $CHROME");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let mut scripts = String::new();
    for deck in decks {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(deck);
        let build = Command::new(env!("CARGO_BIN_EXE_animotion"))
            .args(["build", "--format", format, "--out"])
            .args([dir.path(), &source])
            .output()
            .unwrap();
        assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
        let name = source.file_stem().unwrap().to_str().unwrap().to_owned();
        if format == "component" {
            scripts.push_str(&format!("<script type=\"module\" src=\"/{name}.js\"></script>\n"));
        } else {
            scripts = std::fs::read_to_string(dir.path().join(format!("{name}.html"))).unwrap();
        }
    }
    let page = format!(
        "<!doctype html><meta charset=\"utf-8\">
        <style>
            :root {{ font-size: 24px }}
            body {{ font: 1rem Georgia; width: 800px; margin: 0; line-height: 3 }}
            .site p {{ color: rgb(1, 1, 1); letter-spacing: 9px }}
        </style>
        <script>
            window.log = [];
            window.check = (name, ok) => log.push((ok ? 'pass ' : 'FAIL ') + name);
            onerror = (message) => check('error: ' + message, false);
            onunhandledrejection = (event) => check('rejection: ' + event.reason, false);
            window.wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
            window.key = async (key, ms = 1500) => {{
                const keyCode = {{ ArrowRight: 39, ArrowLeft: 37, ' ': 32 }}[key];
                const event = new KeyboardEvent('keydown', {{ key, keyCode, bubbles: true, composed: true }});
                document.dispatchEvent(event);
                await wait(ms);
            }};
        </script>
        {body}\n{scripts}
        <script type=\"module\">
            await wait(800);
            try {{ {script} }} catch (error) {{ check(String(error.stack), false); }}
            fetch('/log', {{ method: 'POST', body: log.join('\\n') }});
        </script>"
    );
    std::fs::write(dir.path().join("test.html"), page).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/test.html", listener.local_addr().unwrap());
    let (sender, receiver) = mpsc::channel();
    let root = dir.path().to_owned();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (root, sender) = (root.clone(), sender.clone());
            std::thread::spawn(move || answer(stream, &root, &sender));
        }
    });

    let mut browser = Command::new(chrome)
        .args(["--headless", "--no-sandbox", "--disable-gpu", "--window-size=1000,900"])
        .args(["--no-first-run", "--no-proxy-server"])
        .arg(format!("--user-data-dir={}", dir.path().join("profile").display()))
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let log = receiver.recv_timeout(Duration::from_secs(90));
    let _ = browser.kill();
    let _ = browser.wait();
    let log = log.expect("the script did not finish");
    println!("{log}");
    assert!(log.contains("pass ") && !log.contains("FAIL "), "{log}");
}

/// Serves the files of `root`, and passes on what is posted.
fn answer(mut stream: TcpStream, root: &Path, sender: &mpsc::Sender<String>) {
    let mut request = Vec::new();
    let mut buffer = [0; 4096];
    let (head, mut body) = loop {
        let Ok(read @ 1..) = stream.read(&mut buffer) else { return };
        request.extend_from_slice(&buffer[..read]);
        if let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
            let body = request.split_off(end + 4);
            break (String::from_utf8_lossy(&request).to_ascii_lowercase(), body);
        }
    };
    if head.starts_with("post") {
        let length = head.split("content-length: ").nth(1).and_then(|rest| rest.lines().next());
        let length: usize = length.unwrap().trim().parse().unwrap();
        while body.len() < length {
            let Ok(read @ 1..) = stream.read(&mut buffer) else { return };
            body.extend_from_slice(&buffer[..read]);
        }
        let _ = sender.send(String::from_utf8(body).unwrap());
    }
    let path = head.split(' ').nth(1).unwrap().trim_start_matches('/');
    let content = std::fs::read(root.join(path)).unwrap_or_default();
    let kind = if path.ends_with(".js") { "text/javascript" } else { "text/html" };
    let head = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        content.len()
    );
    let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&content));
}

#[test]
fn a_deck_embedded_in_a_site() {
    run(
        &["upstream/demo.svelte"],
        "component",
        "<div class=\"site\"><p id=\"p\">Site</p><animotion-demo></animotion-demo></div>",
        r#"
        const deck = document.querySelector('animotion-demo');
        const root = deck.shadowRoot;
        const reveal = root.querySelector('.reveal');
        const slide = () => [...root.querySelectorAll('section')].findIndex((s) => s.classList.contains('present'));
        const named = [];
        const start = document.startViewTransition;
        document.startViewTransition = function (update) {
            const transition = start.call(document, update);
            const groups = () => document.getAnimations().map((a) => a.effect.pseudoElement ?? '');
            transition.ready.then(() => named.push(groups().filter((p) => p.startsWith('::view-transition'))));
            return transition;
        };

        check('keeps its shape', Math.abs(reveal.offsetWidth / reveal.offsetHeight - 960 / 700) < 0.01);
        check('has its own background', getComputedStyle(reveal).backgroundColor.startsWith('oklch'));
        check('ignores the site root font size', getComputedStyle(root.querySelector('p')).fontSize === '36px');
        check('ignores the site line height', getComputedStyle(reveal).lineHeight !== '72px');
        check('leaves the site alone', getComputedStyle(p).color === 'rgb(1, 1, 1)');
        check('its font is loaded', [...document.fonts].some((f) => f.family.includes('Atkinson')));

        await key('ArrowRight');
        check('ignores keys until it has focus', slide() === 0);
        reveal.focus();
        await key('ArrowRight');
        check('follows keys once it has focus', slide() === 1);

        await key('ArrowRight');
        check('view transitions see into the shadow root', named.at(-1)?.length > 0);
        const sheet = document.querySelector('style[data-animotion="transitions"]');
        check('transition styles are off again', sheet.media === 'not all');

        await key('ArrowRight');
        check('code is highlighted', root.querySelectorAll('.shiki-magic-move-item').length > 5);
        await key('ArrowRight');
        await key('ArrowRight', 3500);
        check('tweens run', root.querySelector('circle').getAttribute('cx') === '400');
        await key('ArrowLeft', 3500);
        check('steps can be undone', root.querySelector('circle').getAttribute('cx') === '0');
        check('the URL is untouched', location.hash === '');

        deck.style.cssText = 'display: block; width: 400px';
        await wait(300);
        check('rescales with its container', /scale\(0\.[34]/.test(root.querySelector('.slides').style.transform));

        const parent = deck.parentElement;
        parent.append(deck);
        await wait(100);
        check('survives a move', slide() === 1 && root.querySelector('.reveal') === reveal);
        deck.remove();
        await wait(100);
        check('cleans up', root.querySelector('.reveal') === null);
        parent.append(deck);
        await wait(800);
        check('can come back', slide() === 0);
        "#,
    );
}

#[test]
fn file_based_slides_and_auto_animate() {
    run(
        &["features/files.svelte"],
        "component",
        "<animotion-files></animotion-files>",
        r#"
        const root = document.querySelector('animotion-files').shadowRoot;
        const text = () => root.querySelector('section.present p');
        check('slides are in numeric order', root.querySelectorAll('section').length === 3 && text().textContent === 'first');
        root.querySelector('.reveal').focus();
        await key('ArrowRight');
        const from = text().getBoundingClientRect().top;
        await key('ArrowRight', 300);
        const halfway = text().getBoundingClientRect().top;
        await wait(1500);
        const to = text().getBoundingClientRect().top;
        check('auto-animate moves the match', from < halfway - 5 && halfway < to - 5);
        check('hash and history are off', location.hash === '');
        "#,
    );
}

#[test]
fn a_widget_that_is_no_deck() {
    run(
        &["features/widget.svelte"],
        "component",
        "<animotion-widget start=\"5\"></animotion-widget><animotion-widget></animotion-widget>",
        r#"
        const [first, second] = [...document.querySelectorAll('animotion-widget')].map((e) => e.shadowRoot);
        const style = (selector) => getComputedStyle(first.querySelector(selector));
        first.querySelector('button').click();
        await wait(50);
        check('attributes are props', first.querySelector('output').textContent === '7');
        check('instances share module state', second.querySelector('output').textContent === '2');
        check('@theme colors work', style('div').backgroundColor === 'rgb(1, 2, 3)');
        check('arbitrary values work', style('button').paddingLeft === '18px');
        check('scoped styles work', style('output').fontWeight === '900');
        check(':root and @import work', style('output').letterSpacing === '7px');
        check('url() is inlined', style('output').backgroundImage.startsWith('url("data:image/png'));
        check('images are inlined', first.querySelector('img').naturalWidth === 2);
        check('?raw gives the source', Number(first.querySelector('code').textContent) > 5);
        check('nested components have their classes', style('i').width === '8px');
        check('takes the font of the site', style('div').fontFamily === 'Georgia');
        "#,
    );
}

#[test]
fn a_page_of_its_own() {
    run(
        &["upstream/demo.svelte"],
        "html",
        "",
        r#"
        const slide = () => [...document.querySelectorAll('section')].findIndex((s) => s.classList.contains('present'));
        check('fills the window', document.querySelector('.reveal').offsetHeight === innerHeight);
        await key('ArrowRight');
        check('follows keys at once', slide() === 1);
        await key('ArrowRight');
        await key('ArrowRight');
        check('code is highlighted', document.querySelectorAll('.shiki-magic-move-item').length > 5);
        "#,
    );
}
