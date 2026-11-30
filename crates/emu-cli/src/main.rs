use clap::Parser;

/// Emulador clean-room de Nintendo Switch (em desenvolvimento).
#[derive(Parser)]
#[command(version)]
struct Cli {}

fn main() -> anyhow::Result<()> {
    let _cli = Cli::parse();
    println!("switch-emu: nada para executar ainda");
    Ok(())
}
