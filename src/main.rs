use anyhow::Context;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use clap_complete::{Shell, generate};
use same_file::Handle;
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

mod help;

const LOCALES: [&str; 8] = ["cn", "hk", "tw", "tw2", "tw2g", "twp", "jp", "t"];

#[derive(Parser, Debug)]
#[command(
    name = "opencc-cli",
    version,
    about = help::ABOUT,
    long_about = help::LONG_ABOUT,
    override_usage = help::USAGE,
    help_template = "{name} {version}\n{about-with-newline}\n{usage-heading} {usage}\n\n{all-args}{after-help}",
    disable_help_subcommand = true,
    subcommand_value_name = "COMMAND"
)]
struct Cli {
    #[arg(
        short,
        long,
        value_name = "LOCALE",
        default_value = "cn",
        value_parser = LOCALES,
        hide_possible_values = true,
        help = "Locale of the input text",
        long_help = "Locale the input text is written in. Must match the input; it is not auto-detected.\nOne of: cn, tw2, tw2g, twp, tw, hk, jp, t (see Locales below)."
    )]
    from: String,

    #[arg(
        short,
        long,
        value_name = "LOCALE",
        default_value = "tw2",
        value_parser = LOCALES,
        hide_possible_values = true,
        help = "Locale of the output text",
        long_help = "Locale to convert the text into. Use tw2 for Taiwan output (recommended), tw2g for legal, medical or news text.\nOne of: cn, tw2, tw2g, twp, tw, hk, jp, t (see Locales below)."
    )]
    to: String,

    #[arg(
        short,
        long,
        value_name = "FILE",
        help = "Read from FILE instead of stdin",
        long_help = "Read input from FILE. Without this option, input is read from stdin."
    )]
    input: Option<PathBuf>,

    #[arg(
        short,
        long,
        value_name = "FILE",
        help = "Write to FILE instead of stdout (overwrites)",
        long_help = "Write output to FILE, creating or overwriting it. Without this option, output\ngoes to stdout. May be the same file as --input to convert it in place."
    )]
    output: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Print a shell completion script to stdout
    #[command(
        long_about = "Print a shell completion script to stdout.\n\nExample: opencc-cli completions zsh > ~/.zfunc/_opencc-cli"
    )]
    Completions {
        /// Shell to generate completions for
        #[arg(value_parser = clap::value_parser!(Shell))]
        shell: Shell,
    },
}

fn cli_command() -> clap::Command {
    Cli::command()
        .after_help(help::after_help())
        .after_long_help(help::after_long_help())
}

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {}", err);
        std::process::exit(1);
    }
}

/// Whether `output` already exists and is the file the input is read from, also when
/// it is reached through a link, another spelling of the path, or redirected stdin.
fn is_input_file(input: Option<&File>, output: &Path) -> bool {
    // Opening a named pipe could block, and only a regular file can lose its content.
    if !output.metadata().is_ok_and(|metadata| metadata.is_file()) {
        return false;
    }
    let input = match input {
        // Compare the open file: opening a named pipe again could block as well.
        Some(file) => file.try_clone().and_then(Handle::from_file),
        None => Handle::stdin(),
    };
    matches!((input, Handle::from_path(output)), (Ok(input), Ok(output)) if input == output)
}

fn create_output(path: &Path) -> anyhow::Result<File> {
    File::create(path).with_context(|| format!("Failed to create output file '{}'", path.display()))
}

fn run() -> anyhow::Result<()> {
    let cli = Cli::from_arg_matches(&cli_command().get_matches()).unwrap_or_else(|e| e.exit());

    if let Some(Commands::Completions { shell }) = cli.command {
        let mut cmd = cli_command();
        generate(shell, &mut cmd, "opencc-cli", &mut io::stdout());
        return Ok(());
    }

    let converter = opencc_rust::converter(&cli.from, &cli.to).with_context(|| {
        format!(
            "Failed to create converter from '{}' to '{}'",
            cli.from, cli.to
        )
    })?;

    let input = match &cli.input {
        Some(path) => Some(
            File::open(path)
                .with_context(|| format!("Failed to open input file '{}'", path.display()))?,
        ),
        None => None,
    };
    let in_place = match &cli.output {
        Some(path) => is_input_file(input.as_ref(), path),
        None => false,
    };
    let mut reader: Box<dyn BufRead> = match input {
        Some(file) => Box::new(BufReader::new(file)),
        None => Box::new(BufReader::new(io::stdin())),
    };

    match &cli.output {
        // Creating the file empties it, so read and convert everything first.
        Some(path) if in_place => {
            let mut converted = Vec::new();
            convert(&converter, &mut reader, &mut converted)?;
            create_output(path)?
                .write_all(&converted)
                .context("Failed to write to output")
        }
        Some(path) => convert(
            &converter,
            &mut reader,
            &mut BufWriter::new(create_output(path)?),
        ),
        None => convert(&converter, &mut reader, &mut BufWriter::new(io::stdout())),
    }
}

fn convert(
    converter: &opencc_rust::Converter,
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> anyhow::Result<()> {
    let mut line = String::new();
    loop {
        line.clear();
        let bytes_read = reader
            .read_line(&mut line)
            .context("Failed to read line from input")?;
        if bytes_read == 0 {
            break;
        }
        let converted = converter.convert(&line);
        writer
            .write_all(converted.as_bytes())
            .context("Failed to write to output")?;
    }

    writer.flush().context("Failed to flush output")
}
