use std::io::Write;
use std::path::Path;

use libreta_core::docs::{self, DocumentationTopic};
use libreta_core::{Error, Result};

const ALL_COMMANDS: &str =
    "--list, --view, --value, --lines, --check, --export, --set-regions, --show-regions or --url";
const JSON_COMMANDS: &str = "--list, --view, --value, --lines, --check or --cell";
const REVISION_COMMANDS: &str = "--list, --view, --value, --lines, --check or --export";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewQuery {
    pub view_id: String,
    pub line: Option<String>,
    pub column: Option<String>,
}

impl ViewQuery {
    pub fn view(view_id: impl Into<String>) -> Self {
        Self {
            view_id: view_id.into(),
            line: None,
            column: None,
        }
    }

    pub fn cell(
        view_id: impl Into<String>,
        line: impl Into<String>,
        column: impl Into<String>,
    ) -> Self {
        Self {
            view_id: view_id.into(),
            line: Some(line.into()),
            column: Some(column.into()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadlessCommand {
    List,
    View,
    Value,
    Lines,
    Check,
    Export,
    Url,
    SetRegions,
    ShowRegions,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandLineOptions {
    pub root: Option<String>,
    pub port: u16,
    pub port_specified: bool,
    pub command: Option<HeadlessCommand>,
    pub query: Option<ViewQuery>,
    pub views: Option<Vec<String>>,
    pub lines: Option<Vec<String>>,
    pub cell: Option<(String, String)>,
    pub no_open: bool,
    pub output: Option<String>,
    pub regions_table: Option<String>,
    pub regions_file: Option<String>,
    pub at: Option<String>,
    pub json: bool,
    pub names: bool,
    pub verbose: bool,
    pub help: bool,
    pub version: bool,
    pub documentation: Option<DocumentationTopic>,
}

impl Default for CommandLineOptions {
    fn default() -> Self {
        Self {
            root: None,
            port: 5173,
            port_specified: false,
            command: None,
            query: None,
            views: None,
            lines: None,
            cell: None,
            no_open: false,
            output: None,
            regions_table: None,
            regions_file: None,
            at: None,
            json: false,
            names: false,
            verbose: false,
            help: false,
            version: false,
            documentation: None,
        }
    }
}

impl CommandLineOptions {
    pub fn parse(arguments: &[String]) -> Result<Self> {
        let mut root: Option<String> = None;
        let mut index = 0usize;
        if !arguments.is_empty() && !arguments[0].starts_with('-') {
            root = Some(arguments[0].clone());
            index = 1;
        }

        let mut port: u16 = 5173;
        let mut port_specified = false;
        let mut command: Option<HeadlessCommand> = None;
        let mut query: Option<ViewQuery> = None;
        let mut views: Option<Vec<String>> = None;
        let mut lines: Option<Vec<String>> = None;
        let mut cell: Option<(String, String)> = None;
        let mut no_open = false;
        let mut output: Option<String> = None;
        let mut regions_table: Option<String> = None;
        let mut regions_file: Option<String> = None;
        let mut json = false;
        let mut names = false;
        let mut verbose = false;
        let mut at: Option<String> = None;
        let mut documentation: Option<DocumentationTopic> = None;

        while index < arguments.len() {
            let argument = arguments[index].as_str();
            match argument {
                "--port" => {
                    require(arguments, index, 1)?;
                    port_specified = true;
                    index += 1;
                    let parsed: i32 = arguments[index].parse().map_err(|_| {
                        Error::Argument(
                            "--port requires a number from 1 through 65535.".to_string(),
                        )
                    })?;
                    if !(1..=65535).contains(&parsed) {
                        return Err(Error::Argument(
                            "--port requires a number from 1 through 65535.".to_string(),
                        ));
                    }
                    port = parsed as u16;
                }
                "--list" => {
                    require_no_command(command, argument)?;
                    command = Some(HeadlessCommand::List);
                }
                "--view" => {
                    require_no_command(command, argument)?;
                    require(arguments, index, 1)?;
                    command = Some(HeadlessCommand::View);
                    let collected: Vec<String> = arguments[index + 1..]
                        .iter()
                        .take_while(|name| !name.starts_with('-'))
                        .cloned()
                        .collect();
                    if collected.is_empty() {
                        return Err(Error::Argument(
                            "--view requires at least one argument.".to_string(),
                        ));
                    }
                    query = Some(ViewQuery::view(collected[0].clone()));
                    index += collected.len();
                    views = Some(collected);
                }
                "--value" => {
                    require_no_command(command, argument)?;
                    require(arguments, index, 3)?;
                    command = Some(HeadlessCommand::Value);
                    query = Some(ViewQuery::cell(
                        arguments[index + 1].clone(),
                        arguments[index + 2].clone(),
                        arguments[index + 3].clone(),
                    ));
                    index += 3;
                }
                "--lines" => {
                    require_no_command(command, argument)?;
                    command = Some(HeadlessCommand::Lines);
                    let collected: Vec<String> = arguments[index + 1..]
                        .iter()
                        .take_while(|name| !name.starts_with('-'))
                        .cloned()
                        .collect();
                    index += collected.len();
                    lines = Some(collected);
                }
                "--cell" => {
                    require(arguments, index, 2)?;
                    cell = Some((arguments[index + 1].clone(), arguments[index + 2].clone()));
                    index += 2;
                }
                "--no-open" => {
                    no_open = true;
                }
                "--check" => {
                    require_no_command(command, argument)?;
                    command = Some(HeadlessCommand::Check);
                }
                "--export" => {
                    require_no_command(command, argument)?;
                    require(arguments, index, 1)?;
                    command = Some(HeadlessCommand::Export);
                    index += 1;
                    let out = arguments[index].clone();
                    let ext = Path::new(&out)
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_ascii_lowercase());
                    if !matches!(ext.as_deref(), Some("html" | "htm" | "xlsx")) {
                        return Err(Error::Argument(
                            "--export writes a page (.html) or a workbook (.xlsx); name the file for one."
                                .to_string(),
                        ));
                    }
                    output = Some(out);
                }
                "--set-regions" => {
                    require_no_command(command, argument)?;
                    require(arguments, index, 2)?;
                    command = Some(HeadlessCommand::SetRegions);
                    index += 1;
                    regions_table = Some(arguments[index].clone());
                    index += 1;
                    regions_file = Some(arguments[index].clone());
                }
                "--show-regions" => {
                    require_no_command(command, argument)?;
                    require(arguments, index, 2)?;
                    command = Some(HeadlessCommand::ShowRegions);
                    index += 1;
                    regions_table = Some(arguments[index].clone());
                    index += 1;
                    output = Some(arguments[index].clone());
                }
                "--url" => {
                    require_no_command(command, argument)?;
                    command = Some(HeadlessCommand::Url);
                }
                "--json" => {
                    json = true;
                }
                "--names" => {
                    names = true;
                }
                "--verbose" => {
                    verbose = true;
                }
                "--at" => {
                    require(arguments, index, 1)?;
                    index += 1;
                    at = Some(arguments[index].clone());
                }
                "--docs" => {
                    if documentation.is_some() {
                        return Err(Error::Argument("Use --docs only once.".to_string()));
                    }
                    let mut topic = DocumentationTopic::Index;
                    if index + 1 < arguments.len() && !arguments[index + 1].starts_with('-') {
                        index += 1;
                        let name = arguments[index].as_str();
                        topic = docs::try_parse_topic(name).ok_or_else(|| {
                            Error::Argument(format!(
                                "Unknown documentation topic '{name}'. Available: {}.",
                                docs::available_topics()
                            ))
                        })?;
                    }
                    documentation = Some(topic);
                }
                "--help" | "-h" => {
                    return Ok(Self {
                        help: true,
                        ..Default::default()
                    });
                }
                "--version" | "-v" => {
                    return Ok(Self {
                        version: true,
                        ..Default::default()
                    });
                }
                other => {
                    return Err(Error::Argument(format!("Unknown option '{other}'.")));
                }
            }
            index += 1;
        }

        if command.is_some() && port_specified {
            return Err(Error::Argument(format!(
                "--port cannot be combined with {ALL_COMMANDS}."
            )));
        }
        if (matches!(
            command,
            Some(
                HeadlessCommand::Export
                    | HeadlessCommand::Url
                    | HeadlessCommand::SetRegions
                    | HeadlessCommand::ShowRegions
            )
        ) || (command.is_none() && cell.is_none()))
            && json
        {
            return Err(Error::Argument(format!("--json requires {JSON_COMMANDS}.")));
        }
        if names && command != Some(HeadlessCommand::Lines) {
            return Err(Error::Argument("--names requires --lines.".to_string()));
        }
        if verbose && command != Some(HeadlessCommand::Check) {
            return Err(Error::Argument("--verbose requires --check.".to_string()));
        }
        if cell.is_some() && command.is_some() {
            return Err(Error::Argument(
                "--cell opens the page, so it cannot be combined with a headless command."
                    .to_string(),
            ));
        }
        if no_open && command.is_some() {
            return Err(Error::Argument(
                "--no-open leaves the server's page to the caller, so it cannot be combined with a headless command."
                    .to_string(),
            ));
        }
        if at.is_some()
            && !matches!(
                command,
                Some(
                    HeadlessCommand::List
                        | HeadlessCommand::View
                        | HeadlessCommand::Value
                        | HeadlessCommand::Lines
                        | HeadlessCommand::Check
                        | HeadlessCommand::Export
                )
            )
        {
            return Err(Error::Argument(format!(
                "--at reads a book as a revision left it, so it needs {REVISION_COMMANDS}."
            )));
        }
        if documentation.is_some()
            && (root.is_some()
                || command.is_some()
                || port_specified
                || json
                || names
                || verbose
                || cell.is_some())
        {
            return Err(Error::Argument(
                "--docs cannot be combined with a book root or another option.".to_string(),
            ));
        }

        Ok(Self {
            root,
            port,
            port_specified,
            command,
            query,
            views,
            lines,
            cell,
            no_open,
            output,
            regions_table,
            regions_file,
            at,
            json,
            names,
            verbose,
            help: false,
            version: false,
            documentation,
        })
    }

    pub fn print_usage<W: Write>(mut writer: W) -> std::io::Result<()> {
        writeln!(writer, "usage:")?;
        writeln!(
            writer,
            "  libreta [<book-root>] [--port <n>] [--no-open]   (serve book; default first free port from 5173)"
        )?;
        writeln!(
            writer,
            "  libreta [<book-root>] --cell <line> <column> [--no-open] [--json]   (open page at cell)"
        )?;
        writeln!(writer, "  libreta [<book-root>] --list [--json]")?;
        writeln!(
            writer,
            "  libreta [<book-root>] --view <view-id>... [--json]"
        )?;
        writeln!(
            writer,
            "  libreta [<book-root>] --value <view-id> <line> <column> [--json]"
        )?;
        writeln!(
            writer,
            "  libreta [<book-root>] --lines [<line|pattern>...] [--names] [--json]   (exact or * wildcard)"
        )?;
        writeln!(
            writer,
            "  libreta [<book-root>] --check [--verbose] [--json]"
        )?;
        writeln!(
            writer,
            "  libreta [<book-root>] --export <file.html|file.xlsx>"
        )?;
        writeln!(
            writer,
            "  libreta [<book-root>] --set-regions <table.yaml> <regions.json>"
        )?;
        writeln!(
            writer,
            "  libreta [<book-root>] --show-regions <table.yaml> <folder>"
        )?;
        writeln!(
            writer,
            "  libreta [<book-root>] --url   (running server URL)"
        )?;
        writeln!(
            writer,
            "  libreta <book-root> <command> --at <rev>   (read from git revision; with {REVISION_COMMANDS})"
        )?;
        writeln!(
            writer,
            "  libreta --docs [<topic>]   (omit <topic> to list topics)"
        )?;
        writeln!(writer, "  libreta --version")?;
        writeln!(writer)?;
        writeln!(
            writer,
            "omit <book-root> to discover a single book up to 3 folders below cwd."
        )
    }
}

fn require(arguments: &[String], option_index: usize, value_count: usize) -> Result<()> {
    if option_index + value_count >= arguments.len()
        || arguments[option_index + 1..=option_index + value_count]
            .iter()
            .any(|argument| argument.starts_with('-'))
    {
        return Err(Error::Argument(format!(
            "{} requires {value_count} value(s).",
            arguments[option_index]
        )));
    }
    Ok(())
}

fn require_no_command(command: Option<HeadlessCommand>, argument: &str) -> Result<()> {
    if command.is_some() {
        return Err(Error::Argument(format!(
            "Use only one of {ALL_COMMANDS}; found '{argument}' after another."
        )));
    }
    Ok(())
}
