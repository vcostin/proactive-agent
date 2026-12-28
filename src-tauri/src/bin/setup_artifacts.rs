//! Developer setup: install the pinned artifacts into a development tree.
//!
//! Uses the same pins, downloader and installer as the Setup Wizard.
//!
//!   cargo run --manifest-path src-tauri/Cargo.toml --bin setup_artifacts
//!
//! Options:
//!   --binaries-dir DIR   default: <repo>/binaries
//!   --models-dir DIR     default: <repo>/models
//!   --chat-model ID      also download a chat model (see `--list-chat-models`)

use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use proactive_agent_lib::platform::{current_module, LayoutRoots};
use proactive_agent_lib::setup::chat_models::{self, CHAT_MODELS};
use proactive_agent_lib::setup::components::COMPONENTS;
use proactive_agent_lib::setup::download::{human_bytes, Job};
use proactive_agent_lib::setup::install::InstallState;

struct Options {
    roots: LayoutRoots,
    chat_model: Option<String>,
}

fn options() -> Result<Option<Options>, String> {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut roots = LayoutRoots {
        binaries: repo.join("binaries"),
        models: repo.join("models"),
    };
    let mut chat_model = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--binaries-dir" => roots.binaries = value()?.into(),
            "--models-dir" => roots.models = value()?.into(),
            "--chat-model" => chat_model = Some(value()?),
            "--list-chat-models" => {
                for m in CHAT_MODELS {
                    println!("{:<20} {:>8}  {}", m.id, human_bytes(m.pin.size), m.name);
                }
                return Ok(None);
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(Some(Options { roots, chat_model }))
}

/// A one-line progress meter on a terminal, a line per tenth otherwise.
fn meter() -> impl FnMut(u64, u64) + Send {
    let interactive = std::io::stderr().is_terminal();
    let mut last = u64::MAX;
    move |done, total| {
        let percent = (done * 100).checked_div(total).unwrap_or(100);
        let step = if interactive { percent } else { percent / 10 };
        if step == last {
            return;
        }
        last = step;
        if interactive {
            eprint!("\r  {percent:>3}% of {}", human_bytes(total));
            if done >= total {
                eprintln!();
            }
            let _ = std::io::stderr().flush();
        } else {
            eprintln!("  {percent:>3}% of {}", human_bytes(total));
        }
    }
}

async fn run(options: Options) -> Result<(), String> {
    let Options { roots, chat_model } = options;
    let chat_model = chat_model
        .map(|id| chat_models::find(&id).ok_or(format!("unknown chat model {id}")))
        .transpose()?;
    let catalog = current_module().artifacts();

    for component in COMPONENTS {
        let info = component.info(catalog, &roots);
        if info.state == InstallState::Ready {
            println!("{}: ready", info.title);
            continue;
        }
        if !info.downloadable {
            println!("{}: no download for this OS, skipped", info.title);
            continue;
        }
        println!(
            "{}: downloading {}",
            info.title,
            human_bytes(info.download_bytes)
        );
        let job = Job::start(component.id).map_err(|e| e.to_string())?;
        component
            .install(catalog, &roots, &job, &mut meter())
            .await
            .map_err(|e| format!("{}: {e}", info.title))?;
    }

    if let Some(model) = chat_model {
        println!("{}: {}", model.name, human_bytes(model.pin.size));
        let job = Job::start(model.id).map_err(|e| e.to_string())?;
        let path = chat_models::download_model(model, &roots.models, &job, &mut meter())
            .await
            .map_err(|e| format!("{}: {e}", model.name))?;
        println!("saved to {}", path.display());
    }
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let result = match options() {
        Ok(Some(options)) => run(options).await,
        Ok(None) => Ok(()),
        Err(e) => Err(e),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
