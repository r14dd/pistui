use clap::{Args as ClapArgs, Parser, Subcommand, ValueEnum};

#[derive(Parser)]
#[command(
    name = "pistui",
    version,
    about = "See what your agent did: Langfuse traces in the terminal",
    long_about = "See what your agent did: Langfuse traces in the terminal.\n\n\
        `pistui get <trace-id>` prints a trace as the short ordered account of what \
        the agent did. `pistui ls` finds traces. `pistui web` opens the browser UI."
)]
pub struct Args {
    #[command(flatten)]
    pub conn: Conn,

    #[command(subcommand)]
    pub cmd: Option<Cmd>,
}

/// Where the traces come from. Accepted before or after the subcommand.
#[derive(ClapArgs)]
pub struct Conn {
    /// Langfuse host URL (e.g. https://cloud.langfuse.com)
    #[arg(long, env = "LANGFUSE_HOST", global = true)]
    pub host: Option<String>,

    /// Same as --host; the name the official Langfuse CLI also accepts
    #[arg(long, env = "LANGFUSE_BASE_URL", global = true, hide = true)]
    pub base_url: Option<String>,

    /// Langfuse public key
    #[arg(
        long,
        env = "LANGFUSE_PUBLIC_KEY",
        global = true,
        hide_env_values = true
    )]
    pub public_key: Option<String>,

    /// Langfuse secret key
    #[arg(
        long,
        env = "LANGFUSE_SECRET_KEY",
        global = true,
        hide_env_values = true
    )]
    pub secret_key: Option<String>,

    /// Read one trace from a JSON file instead of a server (a trace saved with
    /// "download JSON" on the Langfuse page, or captured from /v2/observations).
    /// Server settings, including LANGFUSE_* variables, are ignored.
    #[arg(long, value_name = "PATH", global = true)]
    pub file: Option<std::path::PathBuf>,

    /// Which Langfuse read API to use. auto asks the server for its version.
    #[arg(long, value_enum, default_value_t = Api::Auto, global = true)]
    pub api: Api,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Api {
    Auto,
    /// /traces, /observations, /scores (Langfuse 3.x)
    Legacy,
    /// /v2/observations, /v3/scores (Langfuse Cloud, 4.x)
    V2,
}

#[derive(Subcommand)]
pub enum Cmd {
    /// Print one trace as the short ordered account of what the agent did
    Get(Get),
    /// List recent traces
    Ls(Ls),
    /// Open the browser UI
    Web(Web),
}

#[derive(ClapArgs)]
pub struct Get {
    /// Trace id. Optional with --file, which holds one trace.
    pub trace_id: Option<String>,

    /// Print one step in full, by its number in the run
    #[arg(long, value_name = "N", conflicts_with = "json")]
    pub step: Option<usize>,

    /// Show every step, nested, instead of the run
    #[arg(long)]
    pub tree: bool,

    /// Only failed steps and the steps around them
    #[arg(long)]
    pub errors: bool,

    /// Do not cut payloads
    #[arg(long)]
    pub full: bool,

    /// Print JSON instead of text
    #[arg(long)]
    pub json: bool,

    /// Print every step, however long the run
    #[arg(long)]
    pub all: bool,

    /// Characters a payload may take before it is cut
    #[arg(long, value_name = "CHARS", default_value_t = 110)]
    pub budget: usize,
}

#[derive(ClapArgs)]
pub struct Ls {
    /// Only traces newer than this: 30m, 2h, 7d
    #[arg(long, value_name = "AGE")]
    pub since: Option<String>,

    /// Only traces whose name contains this
    #[arg(long)]
    pub name: Option<String>,

    /// Only traces of this session, oldest first
    #[arg(long)]
    pub session: Option<String>,

    /// Only traces of this user
    #[arg(long)]
    pub user: Option<String>,

    /// Only traces with this tag
    #[arg(long)]
    pub tag: Option<String>,

    /// Only traces whose root step failed. A failure handled further down,
    /// such as a tool error the agent recovered from, is not visible in a list.
    #[arg(long)]
    pub errors: bool,

    /// Most traces to print
    #[arg(long, default_value_t = 20)]
    pub limit: usize,

    /// Print JSON instead of text
    #[arg(long)]
    pub json: bool,
}

#[derive(ClapArgs)]
pub struct Web {
    /// Port to bind the local server (0 = auto-pick)
    #[arg(long, default_value = "0")]
    pub port: u16,

    /// Don't open the browser automatically
    #[arg(long)]
    pub no_open: bool,

    /// Focus on a single trace by ID
    pub trace: Option<String>,
}
