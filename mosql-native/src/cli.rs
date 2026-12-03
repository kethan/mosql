//! The command line: what the three variants share.
//!
//! A native server is usually run by something that is not a person —
//! a container's entry point, a service manager, a pipeline — so the
//! program has to be able to say what it is and check that the world is
//! in order before it starts serving. All three variants answer the same
//! arguments the same way, so the arguments live here, in the core,
//! and not three times over in the variants.
//!
//! ```text
//! mosql-native-sqlite --check      # is the database there?
//! mosql-native-sqlite --migrate    # make the tables, and stop
//! mosql-native-sqlite              # serve
//! ```

use std::net::SocketAddr;

/// What the program was asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Serve the API.
    Serve,
    /// Open the database and report whether it answers.
    Check,
    /// Make the tables the engine needs, and stop.
    Migrate,
    /// Print the help, and stop.
    Help,
    /// Print the version, and stop.
    Version,
}

/// The command line, read.
#[derive(Debug, Clone, Default)]
pub struct Cli {
    /// What to do.
    pub command: Command,
    /// The database's URL, if the command line named one.
    pub database_url: Option<String>,
    /// The address to listen on, if the command line named one.
    pub listen: Option<SocketAddr>,
    /// How many connections are served at once, if the command line named one.
    pub threads: Option<usize>,
}

impl Default for Command {
    fn default() -> Command {
        Command::Serve
    }
}

impl Cli {
    /// Read the command line.
    ///
    /// The arguments are the ones after the program's own name. An
    /// unknown argument is refused rather than ignored: a program that
    /// silently does something else than it was asked is worse than one
    /// that stops.
    pub fn parse(args: &[String]) -> Result<Cli, String> {
        let mut cli = Cli::default();
        let mut help = false;
        let mut version = false;
        let mut index = 0;
        while index < args.len() {
            let argument = args[index].as_str();
            match argument {
                "-h" | "--help" => help = true,
                "-V" | "--version" => version = true,
                "--check" => cli.command = Command::Check,
                "--migrate" => cli.command = Command::Migrate,
                "--url" => {
                    index += 1;
                    cli.database_url = Some(value(args, index, "--url")?);
                }
                "--listen" => {
                    index += 1;
                    let address = value(args, index, "--listen")?;
                    cli.listen =
                        Some(address.parse().map_err(|error| {
                            format!("the listen address is not usable: {error}")
                        })?);
                }
                "--threads" => {
                    index += 1;
                    let count = value(args, index, "--threads")?;
                    cli.threads = Some(
                        count
                            .trim()
                            .parse::<usize>()
                            .map_err(|_| "the number of threads must be a number".to_string())?
                            .max(1),
                    );
                }
                other => return Err(format!("unknown argument '{other}'")),
            }
            index += 1;
        }
        // The help and the version are asked for rather than chosen, so
        // they win over whatever else was on the line.
        if help {
            cli.command = Command::Help;
        } else if version {
            cli.command = Command::Version;
        }
        Ok(cli)
    }

    /// Put the command line's answers into the configuration.
    ///
    /// The command line wins over the environment: it was typed later,
    /// and by the person who is watching.
    pub fn apply(&self, mut config: crate::Config) -> crate::Config {
        if let Some(url) = &self.database_url {
            config.database_url = url.clone();
        }
        if let Some(listen) = self.listen {
            config.listen = listen;
        }
        if let Some(threads) = self.threads {
            config.threads = threads;
        }
        config
    }
}

/// The value of an argument that takes one.
fn value(args: &[String], index: usize, name: &str) -> Result<String, String> {
    args.get(index)
        .cloned()
        .ok_or_else(|| format!("{name} needs a value"))
}

/// The help, for one of the variants.
pub fn usage(name: &str) -> String {
    format!(
        "\
{name} — the authentication engine as a native server

usage:
  {name} [options]

options:
  --check        open the database, report whether it answers, and stop
  --migrate      make the tables the engine needs, and stop
  --url URL      the database's URL (overrides MOSQL_DATABASE_URL)
  --listen ADDR  the address to listen on (overrides MOSQL_LISTEN)
  --threads N    how many connections are served at once
  -h, --help     print this help
  -V, --version  print the version

environment:
  MOSQL_DATABASE_URL   the database (required)
  MOSQL_LISTEN         the address to listen on (0.0.0.0:8787)
  MOSQL_THREADS        how many connections are served at once
  MOSQL_DATABASE_POOL  how many database connections are kept open
  MOSQL_BLOB_DIR       where the blobs are kept
  BETTER_AUTH_URL      the public origin
  BETTER_AUTH_SECRET   the signing key, 32 characters or more"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn the_default_is_to_serve() {
        let cli = Cli::parse(&[]).expect("the command line");
        assert_eq!(cli.command, Command::Serve);
    }

    #[test]
    fn the_commands_are_read() {
        assert_eq!(
            Cli::parse(&args(&["--check"]))
                .expect("the command line")
                .command,
            Command::Check
        );
        assert_eq!(
            Cli::parse(&args(&["--migrate"]))
                .expect("the command line")
                .command,
            Command::Migrate
        );
        assert_eq!(
            Cli::parse(&args(&["--help"]))
                .expect("the command line")
                .command,
            Command::Help
        );
        assert_eq!(
            Cli::parse(&args(&["-V"]))
                .expect("the command line")
                .command,
            Command::Version
        );
    }

    #[test]
    fn the_help_wins_over_the_rest() {
        let cli = Cli::parse(&args(&["--check", "--help"])).expect("the command line");
        assert_eq!(cli.command, Command::Help);
    }

    #[test]
    fn the_values_are_read() {
        let cli = Cli::parse(&args(&[
            "--url",
            "postgres://localhost/mosql",
            "--listen",
            "127.0.0.1:9000",
            "--threads",
            "4",
        ]))
        .expect("the command line");
        assert_eq!(
            cli.database_url.as_deref(),
            Some("postgres://localhost/mosql")
        );
        assert_eq!(cli.listen.map(|address| address.port()), Some(9000));
        assert_eq!(cli.threads, Some(4));
    }

    #[test]
    fn an_unknown_argument_is_refused() {
        let error = Cli::parse(&args(&["--wat"])).expect_err("the command line");
        assert!(error.contains("--wat"), "{error}");
    }

    #[test]
    fn an_argument_without_its_value_is_refused() {
        let error = Cli::parse(&args(&["--url"])).expect_err("the command line");
        assert!(error.contains("--url"), "{error}");
    }

    #[test]
    fn the_help_names_the_arguments() {
        let help = usage("mosql-native-sqlite");
        for argument in ["--check", "--migrate", "--url", "--listen", "--threads"] {
            assert!(
                help.contains(argument),
                "the help does not mention {argument}"
            );
        }
    }
}
