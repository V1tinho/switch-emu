use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use emu_cpu::{Bus, Cpu, FlatMemory, Step};

/// Emulador clean-room de Nintendo Switch (em desenvolvimento).
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Executa um homebrew .nro sobre o kernel HLE e mostra o que ele imprimir
    /// (svcOutputDebugString).
    RunNro {
        file: PathBuf,
        /// Limite de instruções antes de parar.
        #[arg(long, default_value_t = 500_000_000)]
        max_steps: u64,
        /// Mostra também os eventos do kernel.
        #[arg(long)]
        verbose: bool,
        /// Pasta do computador usada como cartão SD (sdmc:/).
        #[arg(long)]
        sdmc: Option<PathBuf>,
        /// Salva o último quadro mostrado na tela neste arquivo PNG.
        #[arg(long)]
        screenshot: Option<PathBuf>,
    },
    /// Executa um binário AArch64 "cru" (flat) usando syscalls fake no estilo Linux.
    ///
    /// Só para testar a CPU: x8 = número da syscall, `64` = write(fd, buf, len),
    /// `93` = exit(code). Isto NÃO é a ABI do Horizon (Fase 4).
    RunBin {
        file: PathBuf,
        /// Endereço onde o binário é carregado e onde a execução começa.
        #[arg(long, default_value = "0x400000", value_parser = parse_u64)]
        base: u64,
        /// Tamanho da RAM a partir de `base` (o SP começa no fim).
        #[arg(long, default_value = "0x1000000", value_parser = parse_u64)]
        mem_size: u64,
        /// Limite de instruções antes de abortar.
        #[arg(long, default_value_t = 10_000_000)]
        max_steps: u64,
        /// Imprime cada instrução executada em stderr.
        #[arg(long)]
        trace: bool,
    },
}

fn parse_u64(s: &str) -> Result<u64, String> {
    let r = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(&hex.replace('_', ""), 16),
        None => s.replace('_', "").parse(),
    };
    r.map_err(|e| e.to_string())
}

fn main() -> Result<ExitCode> {
    match Cli::parse().cmd {
        Cmd::RunNro {
            file,
            max_steps,
            verbose,
            sdmc,
            screenshot,
        } => {
            let bytes =
                std::fs::read(&file).with_context(|| format!("lendo {}", file.display()))?;
            let mut p = emu_kernel::Process::from_nro(&bytes)?;
            p.sdmc_root = sdmc;
            let stop = p.run(max_steps);
            print!("{}", p.output);
            if verbose {
                for l in &p.log {
                    eprintln!("[kernel] {l}");
                }
            }
            eprintln!("[switch-emu] {stop} após {} instruções", p.ticks());
            if p.display.frames_presented > 0 {
                eprintln!(
                    "[switch-emu] {} quadro(s) mostrados na tela",
                    p.display.frames_presented
                );
            }
            if let Some(path) = screenshot {
                match &p.display.last_frame {
                    Some(f) => {
                        image::RgbaImage::from_raw(f.width, f.height, f.rgba.clone())
                            .context("quadro com tamanho inconsistente")?
                            .save(&path)
                            .with_context(|| format!("salvando {}", path.display()))?;
                        eprintln!("[switch-emu] último quadro salvo em {}", path.display());
                    }
                    None => eprintln!("[switch-emu] nenhum quadro foi mostrado; nada a salvar"),
                }
            }
            Ok(match stop {
                emu_kernel::Stop::Exited | emu_kernel::Stop::Returned { .. } => ExitCode::SUCCESS,
                _ => ExitCode::FAILURE,
            })
        }
        Cmd::RunBin {
            file,
            base,
            mem_size,
            max_steps,
            trace,
        } => {
            let code = std::fs::read(&file).with_context(|| format!("lendo {}", file.display()))?;
            let size = usize::try_from(mem_size)?;
            if code.len() > size {
                bail!("binário ({} bytes) maior que a memória", code.len());
            }
            let mut mem = FlatMemory::new(base, size);
            mem.load(base, &code)?;
            let mut cpu = Cpu::new();
            cpu.pc = base;
            cpu.sp = (base + mem_size) & !0xF;
            let status = run(&mut cpu, &mut mem, max_steps, trace)?;
            Ok(ExitCode::from(status))
        }
    }
}

const SYS_WRITE: u64 = 64;
const SYS_EXIT: u64 = 93;

fn run(cpu: &mut Cpu, mem: &mut FlatMemory, max_steps: u64, trace: bool) -> Result<u8> {
    let mut out = std::io::stdout().lock();
    for _ in 0..max_steps {
        if trace {
            let insn = mem.fetch(cpu.pc).unwrap_or(0);
            eprintln!("{:#012x}: {insn:08x}  {:?}", cpu.pc, emu_cpu::decode(insn));
        }
        match cpu.step(mem) {
            Ok(Step::Continue) => {}
            Ok(Step::Svc(_)) => match cpu.x(8) {
                SYS_WRITE => {
                    let (fd, buf, len) = (cpu.x(0), cpu.x(1), cpu.x(2));
                    let mut bytes = vec![0; usize::try_from(len)?];
                    match mem.read(buf, &mut bytes) {
                        Ok(()) if fd == 1 || fd == 2 => {
                            out.write_all(&bytes)?;
                            cpu.set_x(0, len);
                        }
                        Ok(()) => cpu.set_x(0, -9i64 as u64), // EBADF
                        Err(_) => cpu.set_x(0, -14i64 as u64), // EFAULT
                    }
                }
                SYS_EXIT => {
                    out.flush()?;
                    return Ok(cpu.x(0) as u8);
                }
                n => bail!("syscall fake {n} não suportada em pc={:#x}", cpu.pc - 4),
            },
            Err(e) => {
                out.flush()?;
                eprintln!("{cpu:#x?}");
                bail!(e);
            }
        }
    }
    bail!("limite de {max_steps} instruções atingido")
}
