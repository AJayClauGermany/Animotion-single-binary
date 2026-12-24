use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use animotion::bundle::{self, Options};
use animotion::deck::{self, Deck, Extras};
use animotion::{Target, npm, serve};
use anyhow::{Context, Result, ensure};
use clap::{Args, Parser, Subcommand, ValueEnum};

/// Animotion slides and Svelte widgets for any website. No Node, Bun or Deno.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start a deck from an example
    New {
        /// The file to create, such as `decks/hello.svelte`
        path: PathBuf,
    },
    /// Preview decks in the browser, with live reload
    Dev {
        #[command(flatten)]
        input: Input,
        #[arg(long, default_value_t = 4242)]
        port: u16,
    },
    /// Compile decks into files to embed
    Build {
        #[command(flatten)]
        input: Input,
        /// The output directory
        #[arg(short, long, default_value = "dist")]
        out: PathBuf,
        #[arg(short, long, value_enum, default_value_t = Format::All)]
        format: Format,
        /// Build again whenever a source changes
        #[arg(short, long)]
        watch: bool,
        /// Keep the output readable
        #[arg(long)]
        no_minify: bool,
    },
    /// Print the licenses of the JavaScript and fonts that decks include
    Licenses,
}

#[derive(Args)]
struct Input {
    /// `.svelte` files, or directories of them
    #[arg(default_value = ".")]
    decks: Vec<PathBuf>,
    /// Include a `<Code>` language that the sources do not spell out
    #[arg(long)]
    lang: Vec<String>,
    /// Include a `<Code>` theme that the sources do not spell out
    #[arg(long)]
    theme: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Format {
    /// Both of the others
    All,
    /// `<name>.js`, which defines `<animotion-name>`
    Component,
    /// `<name>.html`, for an iframe
    Html,
}

impl Input {
    fn extras(&self) -> Extras {
        Extras { langs: self.lang.clone(), themes: self.theme.clone() }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{} {error:#}", paint("31", "error:"));
            ExitCode::FAILURE
        }
    }
}

fn paint(color: &str, text: &str) -> String {
    match std::io::stderr().is_terminal() {
        true => format!("\x1b[{color}m{text}\x1b[0m"),
        false => text.to_owned(),
    }
}

/// `false` when it ran, but some deck did not build.
fn run(cli: Cli) -> Result<bool> {
    match cli.command {
        Command::New { path } => new(&path).map(|()| true),
        Command::Dev { input, port } => {
            serve::serve(input.decks.clone(), input.extras(), port).map(|()| true)
        }
        Command::Build { input, out, format, watch, no_minify } => {
            let options = Options { extras: input.extras(), minify: !no_minify, dev: false };
            let once = || build(&input.decks, &out, format, &options);
            if !watch {
                return once();
            }
            loop {
                // Watch first, so that a change during the build is not lost.
                let changes = serve::watch(&input.decks, Some(&out))?;
                if let Err(error) = once() {
                    eprintln!("{} {error:#}", paint("31", "error:"));
                }
                eprintln!("watching for changes");
                changes.wait();
            }
        }
        Command::Licenses => {
            for name in npm::names() {
                for (file, text) in npm::licenses(name) {
                    println!("==== {name} ({file})\n\n{}\n", text.trim());
                }
            }
            Ok(true)
        }
    }
}

fn new(path: &Path) -> Result<()> {
    let path = path.with_extension("svelte");
    ensure!(!path.exists(), "{} already exists", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, include_str!("../runtime/template/deck.svelte"))?;
    println!("created {}\n\nnext: animotion dev {0}", path.display());
    Ok(())
}

fn build(inputs: &[PathBuf], out: &Path, format: Format, options: &Options) -> Result<bool> {
    let decks = deck::find(inputs)?;
    std::fs::create_dir_all(out).with_context(|| out.display().to_string())?;
    let targets: &[(Target, &str)] = match format {
        Format::All => &[(Target::Component, "js"), (Target::Page, "html")],
        Format::Component => &[(Target::Component, "js")],
        Format::Html => &[(Target::Page, "html")],
    };

    let runtime = serve::runtime()?;
    let mut ok = true;
    for deck in &decks {
        for (i, (target, extension)) in targets.iter().enumerate() {
            let built = match runtime.block_on(bundle::build(deck, *target, options)) {
                Ok(built) => built,
                Err(error) => {
                    eprintln!("{} {}\n{error:#}\n", paint("31", "failed"), deck.entry.display());
                    ok = false;
                    break;
                }
            };
            // Both targets compile the same sources, so they have the same warnings.
            for warning in built.warnings.iter().filter(|_| i == 0) {
                eprintln!("{} {warning}", paint("33", "warning:"));
            }
            let path = out.join(format!("{}.{extension}", deck.name));
            std::fs::write(&path, &built.code).with_context(|| path.display().to_string())?;
            report(deck, *target, &path, built.code.len());
        }
    }
    Ok(ok)
}

fn report(deck: &Deck, target: Target, path: &Path, size: usize) {
    let size = size.div_ceil(1000);
    let usage = match target {
        Target::Component => format!("<{}>", deck.tag()),
        Target::Page => "<iframe>".to_owned(),
    };
    println!("{:<40} {size:>5} kB  {usage}", path.display().to_string());
}
