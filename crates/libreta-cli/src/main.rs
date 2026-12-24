mod cli;
mod headless;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use libreta_core::docs;
use libreta_core::{
    BookDiscovery, CALCULATION_STACK, CellLink, CellPage, Error, full_path, relative_path,
    resolve_assets_dir, to_json_terminal,
};
use libreta_server::{
    BookStore, Browser, InstanceRegistry, LibretaServer, ServerInstance, Viewers, post_cell,
};
use serde::Deserialize;

use crate::cli::CommandLineOptions;

fn main() -> ExitCode {
    std::thread::Builder::new()
        .stack_size(CALCULATION_STACK)
        .spawn(run)
        .expect("start the main thread")
        .join()
        .unwrap_or(ExitCode::from(101))
}

fn run() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run_cli(&args) {
        Ok(code) => ExitCode::from(code as u8),
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(1)
        }
    }
}

fn run_cli(args: &[String]) -> libreta_core::Result<i32> {
    let options = match CommandLineOptions::parse(args) {
        Ok(opts) => opts,
        Err(err) => {
            eprintln!("{err}");
            eprintln!("Run 'libreta --help' for usage.");
            return Ok(1);
        }
    };

    if options.help {
        CommandLineOptions::print_usage(std::io::stdout().lock())?;
        return Ok(0);
    }

    if options.version {
        println!("{}", env!("LIBRETA_VERSION"));
        return Ok(0);
    }

    if let Some(topic) = options.documentation {
        docs::write_topic(topic, std::io::stdout().lock())?;
        return Ok(0);
    }

    let root = match resolve_root(&options)? {
        Some(path) => path,
        None => return Ok(1),
    };

    if options.command.is_some() {
        return match headless::run(&root, &options) {
            Ok(code) => Ok(code),
            Err(err) => {
                eprintln!("{}", err.message());
                Ok(1)
            }
        };
    }

    let registry = InstanceRegistry::default_registry();
    if let Some(existing) = registry.find(&root) {
        if options.port_specified && existing.port != options.port {
            eprintln!(
                "{} is already served at {}.",
                root.display(),
                existing.url()
            );
            return Ok(1);
        }
        if let Some((line, column)) = &options.cell {
            return select_cell(&existing, &root, line, column, &options);
        }
        println!("  already serving {} at {}", root.display(), existing.url());
        if !options.no_open {
            Browser::open(&existing.url());
        }
        return Ok(0);
    }

    let assets = resolve_assets_dir();
    let store = Arc::new(BookStore::new(&root, &assets));
    let mut query = String::new();
    if let Some((cell_line, cell_column)) = &options.cell {
        let Some(book) = store.book() else {
            let msg = store
                .catalog()
                .error
                .unwrap_or_else(|| "the book has not loaded".to_string());
            eprintln!("{msg}");
            return Ok(1);
        };
        match CellLink::resolve(&book, cell_line, cell_column) {
            Ok(resolved) => query = resolved.query(),
            Err(err) => {
                eprintln!("{}", err.message());
                return Ok(1);
            }
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(CALCULATION_STACK)
        .build()?;
    rt.block_on(async move {
        let server = match LibretaServer::bind(
            Arc::clone(&store),
            assets.clone(),
            options.port,
            options.port_specified,
            options.no_open,
            false,
        )
        .await
        {
            Ok(s) => s,
            Err(err) => {
                eprintln!("{err}");
                return Ok(1);
            }
        };
        let port = server.port;
        let shutdown = Arc::clone(&server.shutdown);
        let viewers = Arc::clone(&server.viewers);
        let view_count = store.catalog().views.len();

        println!("  {}", root.display());
        println!("  interface {}", assets.display());
        println!("  {view_count} views, watching for changes, serving http://localhost:{port}");

        let instance = ServerInstance::new(
            std::process::id(),
            root.to_string_lossy().into_owned(),
            port,
        );
        registry.register(&instance)?;
        let _cleanup = ServerCleanup {
            registry: &registry,
            instance: &instance,
            store: &store,
            viewers: &viewers,
        };

        if let Some((line, column)) = &options.cell {
            show_cell(
                &format!("{}{query}", instance.url()),
                0,
                line,
                column,
                !options.no_open,
                options.json,
            )?;
        } else if !options.no_open {
            Browser::open(&instance.url());
        }

        let sig_shutdown = Arc::clone(&shutdown);
        tokio::spawn(async move {
            wait_for_signal().await;
            sig_shutdown.notify_waiters();
        });

        server.serve().await?;
        Ok(0)
    })
}

struct ServerCleanup<'a> {
    registry: &'a InstanceRegistry,
    instance: &'a ServerInstance,
    store: &'a BookStore,
    viewers: &'a Viewers,
}

impl Drop for ServerCleanup<'_> {
    fn drop(&mut self) {
        self.registry.unregister(self.instance);
        self.store.dispose();
        self.viewers.dispose();
    }
}

#[derive(Deserialize)]
struct CellAnswerWire {
    query: String,
    pages: usize,
}

fn select_cell(
    server: &ServerInstance,
    root: &Path,
    line: &str,
    column: &str,
    options: &CommandLineOptions,
) -> libreta_core::Result<i32> {
    let (status, body) = post_cell(server.port, line, column)?;
    if matches!(status, 404 | 405) && body.is_empty() {
        return match CellLink::query(root, line, column) {
            Ok(query) => {
                show_cell(
                    &format!("{}{query}", server.url()),
                    0,
                    line,
                    column,
                    !options.no_open,
                    options.json,
                )?;
                Ok(0)
            }
            Err(err) => {
                eprintln!("{}", err.message());
                Ok(1)
            }
        };
    }
    if !(200..300).contains(&status) {
        eprintln!("{body}");
        return Ok(1);
    }
    let answer: CellAnswerWire = serde_json::from_str(&body)
        .map_err(|e| Error::InvalidData(format!("invalid /api/cell response: {e}")))?;
    show_cell(
        &format!("{}{}", server.url(), answer.query),
        answer.pages,
        line,
        column,
        !options.no_open,
        options.json,
    )?;
    Ok(0)
}

fn show_cell(
    url: &str,
    pages: usize,
    line: &str,
    column: &str,
    open: bool,
    json: bool,
) -> libreta_core::Result<()> {
    if json {
        let serialized = to_json_terminal(&CellPage {
            url: url.to_string(),
            pages,
        })
        .map_err(|e| Error::InvalidData(format!("JSON serialization failed: {e}")))?;
        println!("{serialized}");
    } else if pages > 0 {
        println!("  selected {line} in {column} on the page at {url}");
    }
    if pages == 0 && open {
        Browser::open(url);
    }
    Ok(())
}

async fn wait_for_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("register SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

fn resolve_root(options: &CommandLineOptions) -> libreta_core::Result<Option<PathBuf>> {
    if let Some(raw_root) = &options.root {
        let root = full_path(Path::new(raw_root))?;
        if options.at.is_none() && !root.join("book.yaml").is_file() {
            eprintln!("book root does not contain book.yaml: {}", root.display());
            return Ok(None);
        }
        return Ok(Some(root));
    }

    let start = std::env::current_dir()?;
    let found = BookDiscovery::find(&start);
    if found.is_empty() {
        eprintln!("no book found under {}; pass a book root.", start.display());
        eprintln!("Run 'libreta --help' for usage.");
        return Ok(None);
    }
    if found.len() > 1 {
        eprintln!(
            "several books under {}; pass the one you want:",
            start.display()
        );
        for candidate in &found {
            eprintln!("  {}", relative_path(&start, candidate).display());
        }
        return Ok(None);
    }
    Ok(Some(found.into_iter().next().unwrap()))
}
