//! JSON-lines automation without a window, graphics context or server.
#[cfg(not(target_arch = "wasm32"))]
fn main() {
    if let Err(error) = run() {
        eprintln!("webcad-cli: {error}");
        std::process::exit(1);
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn run() -> Result<(), String> {
    use std::io::{BufRead, Write};
    use std::sync::Arc;
    let mut input = None;
    let mut output: Option<String> = None;
    let mut demo = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--input" => input = Some(args.next().ok_or("--input requires a path")?),
            "--output" => output = Some(args.next().ok_or("--output requires a path")?),
            "--demo" => demo = true,
            "--help" | "-h" => {
                println!(
                    "webcad-cli [--input file.wcad] [--output result.wcad] [--demo]\nReads one JSON request per stdin line; writes one JSON response per line.\nActions: snapshot, schema, preview, apply. See docs/AUTOMATION.md.\nWith --output, saves only if every request succeeds; existing output files are protected."
                );
                return Ok(());
            }
            _ => return Err(format!("unknown argument {arg}")),
        }
    }
    let mut ed = wcad_app::editor::Editor::new(Arc::new(
        wcad_app::commands::CommandRegistry::with_all_modules(),
    ));
    if let Some(path) = input {
        let bytes = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
        ed.set_document(wcad_doc::file::load(&bytes).map_err(|e| e.to_string())?);
    }
    if demo {
        if ed.doc.electronics != wcad_doc::electronics::Electronics::default() {
            return Err("--demo requires an empty electronics document".into());
        }
        ed.doc.transact("Electronics demo", |tx| {
            *tx.electronics_mut() = wcad_doc::electronics::Electronics::demo()
        });
    }
    let stdout = std::io::stdout();
    let mut stdout = stdout.lock();
    let mut failed = false;
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let response = match wcad_app::automation::execute_json(&mut ed, &line) {
            Ok(result) => {
                serde_json::json!({"ok":true,"result":serde_json::from_str::<serde_json::Value>(&result).map_err(|e| e.to_string())?})
            }
            Err(error) => {
                failed = true;
                serde_json::json!({"ok":false,"error":error})
            }
        };
        writeln!(stdout, "{response}").map_err(|e| e.to_string())?;
        stdout.flush().map_err(|e| e.to_string())?;
    }
    if failed {
        return Err("one or more requests failed; output file was not written".into());
    }
    if let Some(path) = output {
        let compressed = path.to_ascii_lowercase().ends_with(".wcadz");
        let bytes = wcad_doc::file::save(&ed.doc, compressed).map_err(|e| e.to_string())?;
        // A separate output file preserves the human's source even after a malformed batch.
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| format!("{path}: {e}"))?;
        file.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    Ok(())
}
