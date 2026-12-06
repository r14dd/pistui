use clap::{Parser, ValueEnum};

#[derive(Clone, Copy, ValueEnum)]
pub enum Api {
    Auto,
    /// /traces, /observations, /scores (Langfuse 3.x)
    Legacy,
    /// /v2/observations, /v3/scores (Langfuse Cloud, 4.x)
    V2,
}

#[derive(Parser)]
#[command(
    name = "pistui",
    version,
    about = "Interactive UI for exploring Langfuse traces"
)]
pub struct Args {
    /// Langfuse host URL (e.g. https://cloud.langfuse.com)
    #[arg(long, env = "LANGFUSE_HOST", requires_all = ["public_key", "secret_key"])]
    pub host: Option<String>,

    /// Langfuse public key
    #[arg(long, env = "LANGFUSE_PUBLIC_KEY")]
    pub public_key: Option<String>,

    /// Langfuse secret key
    #[arg(long, env = "LANGFUSE_SECRET_KEY")]
    pub secret_key: Option<String>,

    /// Read one trace from a JSON file instead of a server (a trace saved with
    /// "download JSON" on the Langfuse page, or captured from /v2/observations).
    /// Server settings, including LANGFUSE_* variables, are ignored.
    #[arg(long, value_name = "PATH")]
    pub file: Option<std::path::PathBuf>,

    /// Which Langfuse read API to use. auto asks the server for its version.
    #[arg(long, value_enum, default_value_t = Api::Auto)]
    pub api: Api,

    /// Port to bind the local server (0 = auto-pick)
    #[arg(long, default_value = "0")]
    pub port: u16,

    /// Don't open the browser automatically
    #[arg(long)]
    pub no_open: bool,

    /// Focus on a single trace by ID
    #[arg()]
    pub trace: Option<String>,
}
