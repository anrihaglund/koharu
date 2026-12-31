use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use koharu_ml::charspot::CharSpot;

#[derive(Debug, Parser)]
#[command(about = "Run CharSpot OCR on a crop of one text box")]
struct Cli {
    #[arg(short, long, value_name = "FILE")]
    input: PathBuf,

    #[arg(long, default_value_t = false)]
    cpu: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();
    let image = image::open(cli.input)?;

    if cli.cpu {
        koharu_ml::init_cpu().await?;
    } else {
        koharu_ml::init().await?;
    }
    let model = CharSpot::load(koharu_ml::device(cli.cpu)).await?;
    println!("{}", model.inference(&[image])?.join("\n"));
    Ok(())
}
