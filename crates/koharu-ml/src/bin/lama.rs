use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use koharu_ml::lama::{InpaintRequest, LaMa};

#[derive(Debug, Parser)]
struct Cli {
    #[arg(short, long, value_name = "FILE")]
    input: PathBuf,

    #[arg(short, long, value_name = "FILE")]
    mask: PathBuf,

    #[arg(short, long, value_name = "FILE")]
    output: PathBuf,

    #[arg(long, default_value_t = false)]
    cpu: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();
    let image = image::open(&cli.input)?;
    let mask = image::open(&cli.mask)?.to_luma8();

    if cli.cpu {
        koharu_ml::init_cpu().await?;
    } else {
        koharu_ml::init().await?;
    }

    let model = LaMa::load(koharu_ml::device(cli.cpu)).await?;
    let inpainted = model.inference(&image, &mask, &InpaintRequest::default())?;
    inpainted.image.save(cli.output)?;

    Ok(())
}
