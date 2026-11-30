// No Windows, abre só a janela (sem console junto).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! Interface do launcher (egui). Toda a navegação funciona com o controle do
//! Xbox One (ou outro reconhecido pelo `gilrs`), com o teclado ou com o mouse.
//!
//! Variáveis de ambiente úteis para testes e capturas de tela:
//! - `SWITCH_EMU_CONFIG`: caminho do arquivo de configuração.
//! - `SWITCH_EMU_SCRIPT`: ações separadas por vírgula (ex.: `Down,Right,Confirm`),
//!   aplicadas uma por quadro, como se viessem do controle.
//! - `SWITCH_EMU_SCREENSHOT`: salva um PNG da janela nesse caminho e fecha.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Key, Modifiers, RichText, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Vec2,
};
use emu_frontend::input::{Nav, Repeater, map_button, move_in_grid, move_in_list, stick_direction};
use emu_frontend::launch::{LaunchOutcome, launch_streaming};
use emu_frontend::library::{Config, GameEntry, scan};
use emu_frontend::sources::{self, Asset, Release};

const ACCENT: Color32 = Color32::from_rgb(0x3D, 0xA5, 0xFF);
const BG: Color32 = Color32::from_rgb(0x14, 0x16, 0x1B);
const PANEL: Color32 = Color32::from_rgb(0x1D, 0x20, 0x27);
const CARD: Color32 = Color32::from_rgb(0x25, 0x29, 0x32);
const MUTED: Color32 = Color32::from_rgb(0x9A, 0xA3, 0xB2);
const CARD_SIZE: Vec2 = Vec2::new(196.0, 262.0);
const ICON_SIZE: f32 = 172.0;
const GAP: f32 = 18.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Library,
    Homebrew,
    Settings,
}

impl Tab {
    const ALL: [Tab; 3] = [Tab::Library, Tab::Homebrew, Tab::Settings];
    fn title(self) -> &'static str {
        match self {
            Tab::Library => "Biblioteca",
            Tab::Homebrew => "Baixar homebrew",
            Tab::Settings => "Configurações",
        }
    }
}

enum ReleaseState {
    Loading,
    Ready(Release),
    Failed(String),
}

enum Job {
    Release(String, Result<Release, String>),
    Downloaded(Result<PathBuf, String>),
    Launched(u64, LaunchOutcome),
    /// Quadro novo mostrado pelo programa em execução.
    Frame(u64, emu_kernel::display::Frame),
}

/// Execução disparada por "Jogar".
enum PlayState {
    /// Rodando numa thread; o número identifica esta execução.
    Running(u64),
    Done(LaunchOutcome),
}

/// Uma linha da aba de homebrew: o projeto ou um arquivo da release dele.
enum Row {
    Source(usize),
    Asset(usize, Asset),
}

struct App {
    cfg_path: Option<PathBuf>,
    cfg: Config,
    games: Vec<GameEntry>,
    icons: HashMap<PathBuf, Option<TextureHandle>>,
    tab: Tab,
    sel_game: usize,
    /// Rola a grade até o item selecionado no próximo desenho.
    scroll_to_sel: bool,
    cols: usize,
    detail: Option<usize>,
    play: Option<PlayState>,
    /// Último quadro do programa em execução, como textura.
    screen: Option<TextureHandle>,
    run_id: u64,
    sel_row: usize,
    new_source: String,
    releases: HashMap<String, ReleaseState>,
    downloading: bool,
    sel_folder: usize,
    new_folder: String,
    toast: Option<(String, Instant)>,
    jobs_tx: Sender<Job>,
    jobs_rx: Receiver<Job>,
    gilrs: Option<gilrs::Gilrs>,
    stick: (f32, f32),
    dpad_held: Option<Nav>,
    repeater: Repeater,
    started: Instant,
    fullscreen: bool,
    script: VecDeque<Nav>,
    screenshot: Option<PathBuf>,
    screenshot_requested: bool,
    frame: u64,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_style(&cc.egui_ctx);
        let cfg_path = Config::default_path();
        let mut cfg = cfg_path.as_deref().map(Config::load).unwrap_or_default();
        // Primeira execução: usa a pasta "homebrew" ao lado do executável, se houver
        // (o pacote para Windows traz um homebrew de exemplo nela).
        let mut first_run_folder = false;
        if cfg.folders.is_empty()
            && let Some(dir) = std::env::current_exe()
                .ok()
                .and_then(|e| Some(e.parent()?.join("homebrew")))
            && dir.is_dir()
        {
            first_run_folder = cfg.add_folder(dir);
        }
        let (jobs_tx, jobs_rx) = channel();
        let script = std::env::var("SWITCH_EMU_SCRIPT")
            .unwrap_or_default()
            .split(',')
            .filter_map(parse_nav)
            .collect();
        let mut app = Self {
            cfg_path,
            games: scan(&cfg.folders),
            cfg,
            icons: HashMap::new(),
            tab: Tab::Library,
            sel_game: 0,
            scroll_to_sel: true,
            cols: 1,
            detail: None,
            play: None,
            screen: None,
            run_id: 0,
            sel_row: 0,
            new_source: String::new(),
            releases: HashMap::new(),
            downloading: false,
            sel_folder: 0,
            new_folder: String::new(),
            toast: None,
            jobs_tx,
            jobs_rx,
            gilrs: gilrs::Gilrs::new().ok(),
            stick: (0.0, 0.0),
            dpad_held: None,
            repeater: Repeater::default(),
            started: Instant::now(),
            fullscreen: false,
            script,
            screenshot: std::env::var_os("SWITCH_EMU_SCREENSHOT").map(PathBuf::from),
            screenshot_requested: false,
            frame: 0,
        };
        if first_run_folder {
            app.save();
        }
        if app.screenshot.is_none() {
            for repo in app.cfg.sources.clone() {
                app.fetch_release(&repo, &cc.egui_ctx);
            }
        }
        app
    }

    fn save(&mut self) {
        if let Some(p) = &self.cfg_path
            && let Err(e) = self.cfg.save(p)
        {
            self.notify(format!("Não foi possível salvar a configuração: {e}"));
        }
    }

    fn notify(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn rescan(&mut self) {
        self.games = scan(&self.cfg.folders);
        self.icons.clear();
        self.sel_game = self.sel_game.min(self.games.len().saturating_sub(1));
    }

    /// Pasta para onde vão os downloads: a primeira da biblioteca, ou uma
    /// pasta padrão (que passa a fazer parte da biblioteca).
    fn download_dir(&mut self) -> Option<PathBuf> {
        if let Some(f) = self.cfg.folders.first() {
            return Some(f.clone());
        }
        let d = directories::ProjectDirs::from("", "", "switch-emu")?
            .data_dir()
            .join("homebrew");
        self.cfg.add_folder(d.clone());
        self.save();
        Some(d)
    }

    fn fetch_release(&mut self, repo: &str, ctx: &egui::Context) {
        self.releases
            .insert(repo.to_string(), ReleaseState::Loading);
        let (tx, ctx, repo) = (self.jobs_tx.clone(), ctx.clone(), repo.to_string());
        std::thread::spawn(move || {
            let r = sources::latest_release(&repo).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Job::Release(repo, r));
            ctx.request_repaint();
        });
    }

    fn start_download(&mut self, asset: Asset, ctx: &egui::Context) {
        if self.downloading {
            return;
        }
        let Some(dir) = self.download_dir() else {
            self.notify("Não encontrei uma pasta para salvar o download.");
            return;
        };
        self.downloading = true;
        self.notify(format!("Baixando {}...", asset.name));
        let (tx, ctx) = (self.jobs_tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = sources::download(&asset, &dir).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Job::Downloaded(r));
            ctx.request_repaint();
        });
    }

    fn poll_jobs(&mut self, ctx: &egui::Context) {
        while let Ok(job) = self.jobs_rx.try_recv() {
            match job {
                Job::Release(repo, Ok(r)) => {
                    self.releases.insert(repo, ReleaseState::Ready(r));
                }
                Job::Release(repo, Err(e)) => {
                    self.releases.insert(repo, ReleaseState::Failed(e));
                }
                Job::Launched(id, outcome) => {
                    if matches!(self.play, Some(PlayState::Running(r)) if r == id) {
                        if let LaunchOutcome::Ran(r) = &outcome
                            && let Some(f) = &r.last_frame
                        {
                            self.show_frame(ctx, f);
                        }
                        self.play = Some(PlayState::Done(outcome));
                    }
                }
                Job::Frame(id, frame) => {
                    if matches!(self.play, Some(PlayState::Running(r)) if r == id) {
                        self.show_frame(ctx, &frame);
                    }
                }
                Job::Downloaded(r) => {
                    self.downloading = false;
                    match r {
                        Ok(p) => {
                            self.notify(format!("Baixado: {}", p.display()));
                            self.rescan();
                        }
                        Err(e) => self.notify(format!("Falha no download: {e}")),
                    }
                }
            }
        }
    }

    fn show_frame(&mut self, ctx: &egui::Context, f: &emu_kernel::display::Frame) {
        let img = egui::ColorImage::from_rgba_unmultiplied(
            [f.width as usize, f.height as usize],
            &f.rgba,
        );
        match &mut self.screen {
            Some(t) => t.set(img, TextureOptions::NEAREST),
            None => {
                self.screen = Some(ctx.load_texture("tela-do-switch", img, TextureOptions::NEAREST))
            }
        }
    }

    /// "Jogar": executa numa thread para a interface não travar.
    fn start_play(&mut self, idx: usize, ctx: &egui::Context) {
        if matches!(self.play, Some(PlayState::Running(_))) {
            return;
        }
        let Some(entry) = self.games.get(idx).cloned() else {
            return;
        };
        self.run_id += 1;
        let (id, tx, ctx) = (self.run_id, self.jobs_tx.clone(), ctx.clone());
        self.play = Some(PlayState::Running(id));
        self.screen = None;
        std::thread::spawn(move || {
            let (ftx, fctx) = (tx.clone(), ctx.clone());
            let on_frame = move |f: &emu_kernel::display::Frame| {
                let _ = ftx.send(Job::Frame(id, f.clone()));
                fctx.request_repaint();
            };
            // Um bug no emulador não pode deixar a interface esperando para sempre.
            let run = std::panic::AssertUnwindSafe(|| launch_streaming(&entry, on_frame));
            let outcome = std::panic::catch_unwind(run).unwrap_or_else(|e| {
                let msg = e
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                LaunchOutcome::Ran(emu_frontend::launch::RunReport {
                    output: String::new(),
                    stop: format!("erro interno do emulador: {msg}"),
                    success: false,
                    instructions: 0,
                    frames: 0,
                    last_frame: None,
                })
            });
            let _ = tx.send(Job::Launched(id, outcome));
            ctx.request_repaint();
        });
    }

    fn homebrew_rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for (i, repo) in self.cfg.sources.iter().enumerate() {
            rows.push(Row::Source(i));
            if let Some(ReleaseState::Ready(r)) = self.releases.get(repo) {
                rows.extend(r.nro_assets().map(|a| Row::Asset(i, a.clone())));
            }
        }
        rows
    }

    // ---------------------------------------------------------------- entrada

    /// Junta as ações do controle, do teclado e do roteiro de teste.
    fn collect_input(&mut self, ctx: &egui::Context) -> Vec<Nav> {
        let mut out = Vec::new();
        if let Some(g) = &mut self.gilrs {
            while let Some(ev) = g.next_event() {
                match ev.event {
                    gilrs::EventType::ButtonPressed(b, _) => {
                        if let Some(n) = map_button(b) {
                            if matches!(n, Nav::Up | Nav::Down | Nav::Left | Nav::Right) {
                                self.dpad_held = Some(n);
                            } else {
                                out.push(n);
                            }
                        }
                    }
                    gilrs::EventType::ButtonReleased(b, _) => {
                        if map_button(b) == self.dpad_held && self.dpad_held.is_some() {
                            self.dpad_held = None;
                        }
                    }
                    gilrs::EventType::AxisChanged(gilrs::Axis::LeftStickX, v, _) => {
                        self.stick.0 = v
                    }
                    gilrs::EventType::AxisChanged(gilrs::Axis::LeftStickY, v, _) => {
                        self.stick.1 = v
                    }
                    gilrs::EventType::Disconnected => {
                        self.dpad_held = None;
                        self.stick = (0.0, 0.0);
                    }
                    _ => {}
                }
            }
        }
        let held = self
            .dpad_held
            .or(stick_direction(self.stick.0, self.stick.1));
        if let Some(n) = self.repeater.update(held, self.started.elapsed()) {
            out.push(n);
        }

        // Teclado: não rouba teclas enquanto o usuário digita num campo.
        if !ctx.text_edit_focused() {
            let keys = [
                (Key::ArrowUp, Nav::Up),
                (Key::ArrowDown, Nav::Down),
                (Key::ArrowLeft, Nav::Left),
                (Key::ArrowRight, Nav::Right),
                (Key::Enter, Nav::Confirm),
                (Key::Escape, Nav::Back),
                (Key::Backspace, Nav::Back),
                (Key::Q, Nav::PrevTab),
                (Key::E, Nav::NextTab),
                (Key::PageUp, Nav::PrevTab),
                (Key::PageDown, Nav::NextTab),
                (Key::Delete, Nav::Secondary),
                (Key::F5, Nav::Refresh),
                (Key::F11, Nav::ToggleFullscreen),
            ];
            ctx.input_mut(|i| {
                for (k, n) in keys {
                    if i.consume_key(Modifiers::NONE, k) {
                        out.push(n);
                    }
                }
            });
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            ctx.memory_mut(|m| m.stop_text_input());
        }

        if self.frame > 3
            && let Some(n) = self.script.pop_front()
        {
            out.push(n);
        }
        out
    }

    fn handle(&mut self, nav: Nav, ctx: &egui::Context) {
        // Ações globais.
        match nav {
            Nav::ToggleFullscreen => {
                self.fullscreen = !self.fullscreen;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
                return;
            }
            Nav::PrevTab | Nav::NextTab if self.detail.is_none() => {
                let i = Tab::ALL.iter().position(|t| *t == self.tab).unwrap_or(0);
                let n = Tab::ALL.len();
                let j = if nav == Nav::NextTab {
                    (i + 1) % n
                } else {
                    (i + n - 1) % n
                };
                self.tab = Tab::ALL[j];
                return;
            }
            Nav::Refresh => {
                self.rescan();
                self.notify(format!("Biblioteca atualizada: {} itens", self.games.len()));
                return;
            }
            _ => {}
        }

        // Janela de detalhes aberta.
        if let Some(i) = self.detail {
            match nav {
                Nav::Confirm => self.start_play(i, ctx),
                Nav::Back => {
                    self.detail = None;
                    self.play = None;
                }
                _ => {}
            }
            return;
        }

        match self.tab {
            Tab::Library => match nav {
                Nav::Confirm if !self.games.is_empty() => {
                    self.detail = Some(self.sel_game);
                    self.play = None;
                }
                _ => self.sel_game = move_in_grid(self.sel_game, self.games.len(), self.cols, nav),
            },
            Tab::Homebrew => {
                let rows = self.homebrew_rows();
                match nav {
                    Nav::Confirm => match rows.get(self.sel_row) {
                        Some(Row::Source(i)) => {
                            let repo = self.cfg.sources[*i].clone();
                            self.fetch_release(&repo, ctx);
                        }
                        Some(Row::Asset(_, a)) => self.start_download(a.clone(), ctx),
                        None => {}
                    },
                    Nav::Secondary => {
                        let i = match rows.get(self.sel_row) {
                            Some(Row::Source(i) | Row::Asset(i, _)) => *i,
                            None => return,
                        };
                        let repo = self.cfg.sources.remove(i);
                        self.releases.remove(&repo);
                        self.save();
                        self.notify(format!("Fonte removida: {repo}"));
                        self.sel_row = self.sel_row.saturating_sub(1);
                    }
                    _ => self.sel_row = move_in_list(self.sel_row, rows.len(), nav),
                }
            }
            Tab::Settings => match nav {
                Nav::Secondary if self.sel_folder < self.cfg.folders.len() => {
                    let f = self.cfg.folders.remove(self.sel_folder);
                    self.save();
                    self.rescan();
                    self.notify(format!("Pasta removida: {}", f.display()));
                    self.sel_folder = self.sel_folder.saturating_sub(1);
                }
                _ => self.sel_folder = move_in_list(self.sel_folder, self.cfg.folders.len(), nav),
            },
        }
    }

    // ---------------------------------------------------------------- desenho

    fn icon(&mut self, ctx: &egui::Context, idx: usize) -> Option<TextureHandle> {
        let g = self.games.get(idx)?;
        self.icons
            .entry(g.path.clone())
            .or_insert_with(|| {
                let jpeg = g.icon_jpeg.as_ref()?;
                let img = image::load_from_memory(jpeg).ok()?.to_rgba8();
                let size = [img.width() as usize, img.height() as usize];
                let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
                Some(ctx.load_texture(g.path.to_string_lossy(), color, TextureOptions::LINEAR))
            })
            .clone()
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("top")
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(24, 14)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("switch-emu")
                            .size(26.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(32.0);
                    ui.label(RichText::new("LB").color(MUTED));
                    for t in Tab::ALL {
                        let selected = self.tab == t;
                        let text = RichText::new(t.title()).size(19.0).color(if selected {
                            Color32::WHITE
                        } else {
                            MUTED
                        });
                        let r = ui.add(egui::Button::new(text).selected(selected).frame(selected));
                        if r.clicked() {
                            self.tab = t;
                        }
                    }
                    ui.label(RichText::new("RB").color(MUTED));
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        let pad = self.gilrs.as_ref().and_then(|g| {
                            g.gamepads()
                                .find(|(_, p)| p.is_connected())
                                .map(|(_, p)| p.name().to_string())
                        });
                        let (txt, color) = match pad {
                            Some(name) => (
                                format!("Controle: {name}"),
                                Color32::from_rgb(0x5C, 0xD6, 0x7A),
                            ),
                            None if self.gilrs.is_none() => ("Controle indisponível".into(), MUTED),
                            None => ("Nenhum controle conectado".into(), MUTED),
                        };
                        ui.label(RichText::new(txt).color(color));
                    });
                });
            });
    }

    fn bottom_bar(&mut self, ui: &mut egui::Ui) {
        let hints: &[(&str, &str)] = match (self.detail.is_some(), self.tab) {
            (true, _) => &[("A", "Jogar"), ("B", "Voltar")],
            (false, Tab::Library) => &[
                ("A", "Abrir"),
                ("Y", "Recarregar"),
                ("LB/RB", "Abas"),
                ("View", "Tela cheia"),
            ],
            (false, Tab::Homebrew) => &[
                ("A", "Consultar / Baixar"),
                ("X", "Remover fonte"),
                ("LB/RB", "Abas"),
            ],
            (false, Tab::Settings) => &[("X", "Remover pasta"), ("LB/RB", "Abas")],
        };
        egui::Panel::bottom("bottom")
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(24, 10)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some((msg, at)) = &self.toast
                        && at.elapsed().as_secs() < 6
                    {
                        ui.label(RichText::new(msg).color(Color32::WHITE));
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        for (button, action) in hints.iter().rev() {
                            ui.label(RichText::new(*action).color(MUTED));
                            button_badge(ui, button);
                            ui.add_space(14.0);
                        }
                    });
                });
            });
    }

    fn library(&mut self, ui: &mut egui::Ui) {
        if self.games.is_empty() {
            empty_state(
                ui,
                "Sua biblioteca está vazia",
                "Adicione uma pasta com seus homebrews (.nro) ou dumps próprios (.nsp/.xci) em \
                 Configurações, ou baixe homebrew open source na aba Baixar homebrew.",
            );
            return;
        }
        let width = ui.available_width();
        self.cols = (((width + GAP) / (CARD_SIZE.x + GAP)).floor() as usize).max(1);
        let ctx = ui.ctx().clone();
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.add_space(8.0);
                for row in 0..self.games.len().div_ceil(self.cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = GAP;
                        for col in 0..self.cols {
                            let i = row * self.cols + col;
                            if i >= self.games.len() {
                                break;
                            }
                            let tex = self.icon(&ctx, i);
                            let selected = i == self.sel_game;
                            let r = game_card(ui, &self.games[i], tex.as_ref(), selected);
                            if r.clicked() {
                                self.sel_game = i;
                                self.detail = Some(i);
                                self.play = None;
                            }
                            if selected && self.scroll_to_sel {
                                r.scroll_to_me(None);
                            }
                        }
                    });
                    ui.add_space(GAP);
                }
            });
        self.scroll_to_sel = false;
    }
}

fn parse_nav(s: &str) -> Option<Nav> {
    Some(match s.trim() {
        "Up" => Nav::Up,
        "Down" => Nav::Down,
        "Left" => Nav::Left,
        "Right" => Nav::Right,
        "Confirm" => Nav::Confirm,
        "Back" => Nav::Back,
        "PrevTab" => Nav::PrevTab,
        "NextTab" => Nav::NextTab,
        "Secondary" => Nav::Secondary,
        "Refresh" => Nav::Refresh,
        _ => return None,
    })
}

fn setup_style(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals::dark());
    ctx.all_styles_mut(|s| {
        s.visuals.panel_fill = BG;
        s.visuals.window_fill = PANEL;
        s.visuals.selection.bg_fill = ACCENT.gamma_multiply(0.35);
        s.visuals.selection.stroke = Stroke::new(1.0, ACCENT);
        s.spacing.item_spacing = Vec2::new(10.0, 8.0);
        s.spacing.button_padding = Vec2::new(14.0, 8.0);
        for (style, font) in s.text_styles.iter_mut() {
            font.size = match style {
                egui::TextStyle::Heading => 28.0,
                egui::TextStyle::Small => 13.0,
                _ => 17.0,
            };
        }
    });
}

fn button_badge(ui: &mut egui::Ui, text: &str) {
    let color = match text {
        "A" => Color32::from_rgb(0x5C, 0xB8, 0x5C),
        "B" => Color32::from_rgb(0xD9, 0x53, 0x4F),
        "X" => Color32::from_rgb(0x42, 0x8B, 0xCA),
        "Y" => Color32::from_rgb(0xF0, 0xAD, 0x4E),
        _ => Color32::from_gray(90),
    };
    let galley =
        ui.painter()
            .layout_no_wrap(text.into(), FontId::proportional(14.0), Color32::WHITE);
    let size = Vec2::new((galley.size().x + 14.0).max(26.0), 26.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(13), color);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

fn initials(title: &str) -> String {
    title
        .split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}

fn placeholder_color(title: &str) -> Color32 {
    let h = title
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    let palette = [
        Color32::from_rgb(0x2E, 0x5E, 0x8C),
        Color32::from_rgb(0x6B, 0x3F, 0x8C),
        Color32::from_rgb(0x2E, 0x7D, 0x5B),
        Color32::from_rgb(0x8C, 0x55, 0x2E),
        Color32::from_rgb(0x8C, 0x2E, 0x4B),
    ];
    palette[h as usize % palette.len()]
}

fn draw_icon(ui: &egui::Ui, rect: egui::Rect, game: &GameEntry, tex: Option<&TextureHandle>) {
    match tex {
        Some(t) => {
            egui::Image::from_texture(t)
                .corner_radius(CornerRadius::same(10))
                .paint_at(ui, rect);
        }
        None => {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(10), placeholder_color(&game.title));
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                initials(&game.title),
                FontId::proportional(rect.width() * 0.3),
                Color32::from_white_alpha(220),
            );
        }
    }
}

fn game_card(
    ui: &mut egui::Ui,
    game: &GameEntry,
    tex: Option<&TextureHandle>,
    selected: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(CARD_SIZE, Sense::click());
    let p = ui.painter();
    let hovered = resp.hovered();
    p.rect_filled(
        rect,
        CornerRadius::same(14),
        if selected {
            CARD.gamma_multiply(1.4)
        } else {
            CARD
        },
    );
    if selected || hovered {
        let w = if selected { 3.0 } else { 1.5 };
        p.rect_stroke(
            rect,
            CornerRadius::same(14),
            Stroke::new(w, ACCENT),
            StrokeKind::Outside,
        );
    }
    let pad = (CARD_SIZE.x - ICON_SIZE) / 2.0;
    let icon = egui::Rect::from_min_size(rect.min + Vec2::splat(pad), Vec2::splat(ICON_SIZE));
    draw_icon(ui, icon, game, tex);
    let text_pos = egui::pos2(rect.min.x + pad, icon.max.y + 10.0);
    let title = elide(&game.title, 20);
    p.text(
        text_pos,
        egui::Align2::LEFT_TOP,
        title,
        FontId::proportional(16.0),
        Color32::WHITE,
    );
    let sub = game
        .author
        .clone()
        .unwrap_or_else(|| game.kind.label().to_string());
    p.text(
        text_pos + Vec2::new(0.0, 24.0),
        egui::Align2::LEFT_TOP,
        elide(&sub, 24),
        FontId::proportional(13.0),
        MUTED,
    );
    resp
}

fn elide(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max - 1).collect::<String>())
    }
}

fn empty_state(ui: &mut egui::Ui, title: &str, body: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.3);
        ui.label(RichText::new(title).size(26.0).color(Color32::WHITE));
        ui.add_space(8.0);
        ui.label(RichText::new(body).color(MUTED));
    });
}

fn list_row(
    ui: &mut egui::Ui,
    selected: bool,
    indent: f32,
    add: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let frame = egui::Frame::new()
        .fill(if selected {
            CARD.gamma_multiply(1.4)
        } else {
            CARD
        })
        .stroke(if selected {
            Stroke::new(2.0, ACCENT)
        } else {
            Stroke::NONE
        })
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin {
            left: 16 + indent as i8,
            right: 16,
            top: 12,
            bottom: 12,
        });
    let r = frame
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(add);
        })
        .response
        .interact(Sense::click());
    if selected {
        r.scroll_to_me(None);
    }
    r
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.frame += 1;
        self.poll_jobs(&ctx);
        let before = (self.tab, self.sel_game);
        for nav in self.collect_input(&ctx) {
            self.handle(nav, &ctx);
        }
        let moved = before != (self.tab, self.sel_game);

        self.top_bar(ui);
        self.bottom_bar(ui);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(28, 20)),
            )
            .show(ui, |ui| match self.tab {
                Tab::Library => self.library_view(ui, moved),
                Tab::Homebrew => self.homebrew(ui),
                Tab::Settings => self.settings(ui),
            });
        self.detail_modal(&ctx);

        // Mantém o controle responsivo mesmo sem eventos de mouse/teclado.
        ctx.request_repaint_after(std::time::Duration::from_millis(16));

        if let Some(path) = &self.screenshot
            && self.script.is_empty()
            && self.frame >= 30
            && !self.screenshot_requested
            && !matches!(self.play, Some(PlayState::Running(_)))
        {
            self.screenshot_requested = true;
            let (path, ctx2) = (path.clone(), ctx.clone());
            ctx.request_screenshot(move |img| {
                let [w, h] = img.size;
                let rgba: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, rgba) {
                    let _ = buf.save(&path);
                }
                ctx2.send_viewport_cmd(egui::ViewportCommand::Close);
            });
        }
    }
}

impl App {
    fn library_view(&mut self, ui: &mut egui::Ui, moved: bool) {
        ui.horizontal(|ui| {
            ui.heading("Biblioteca");
            ui.label(RichText::new(format!("{} itens", self.games.len())).color(MUTED));
        });
        ui.add_space(12.0);
        if moved {
            self.scroll_to_sel = true;
        }
        self.library(ui);
    }

    fn homebrew(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.heading("Baixar homebrew");
        ui.label(
            RichText::new(
                "Fontes são projetos open source no GitHub. O launcher baixa os arquivos .nro da \
                 release mais recente para a primeira pasta da biblioteca.",
            )
            .color(MUTED),
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.new_source)
                    .hint_text("dono/repositorio ou link do GitHub")
                    .desired_width(420.0),
            );
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if ui.button("Adicionar fonte").clicked() || enter {
                match sources::parse_repo(&self.new_source) {
                    Some(repo) if self.cfg.sources.contains(&repo) => {
                        self.notify("Essa fonte já está na lista.")
                    }
                    Some(repo) => {
                        self.cfg.sources.push(repo.clone());
                        self.save();
                        self.fetch_release(&repo, &ctx);
                        self.new_source.clear();
                    }
                    None => self.notify("Use o formato dono/repositorio ou um link do GitHub."),
                }
            }
        });
        ui.add_space(14.0);

        let rows = self.homebrew_rows();
        if rows.is_empty() {
            empty_state(
                ui,
                "Nenhuma fonte ainda",
                "Adicione o repositório de um homebrew open source.",
            );
            return;
        }
        self.sel_row = self.sel_row.min(rows.len() - 1);
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                for (n, row) in rows.iter().enumerate() {
                    let selected = n == self.sel_row;
                    let r = match row {
                        Row::Source(i) => {
                            let repo = self.cfg.sources[*i].clone();
                            let status = match self.releases.get(&repo) {
                                None => "pressione A para consultar".to_string(),
                                Some(ReleaseState::Loading) => "consultando...".to_string(),
                                Some(ReleaseState::Failed(e)) => format!("erro: {e}"),
                                Some(ReleaseState::Ready(r)) => {
                                    let count = r.nro_assets().count();
                                    let name = r
                                        .name
                                        .clone()
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or(r.tag_name.clone());
                                    if count == 0 {
                                        format!("{name}: nenhum .nro nesta release")
                                    } else {
                                        format!("{name}: {count} arquivo(s) .nro")
                                    }
                                }
                            };
                            list_row(ui, selected, 0.0, |ui| {
                                ui.label(
                                    RichText::new(&repo)
                                        .size(18.0)
                                        .strong()
                                        .color(Color32::WHITE),
                                );
                                ui.label(RichText::new(status).color(MUTED));
                            })
                        }
                        Row::Asset(_, a) => {
                            let size = format!("{:.1} MB", a.size as f64 / 1_048_576.0);
                            list_row(ui, selected, 28.0, |ui| {
                                ui.label(RichText::new(&a.name).color(Color32::WHITE));
                                ui.label(RichText::new(size).color(MUTED));
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(RichText::new("Baixar").color(ACCENT));
                                });
                            })
                        }
                    };
                    if r.clicked() {
                        self.sel_row = n;
                        self.handle(Nav::Confirm, &ctx);
                    }
                    ui.add_space(6.0);
                }
            });
    }

    fn settings(&mut self, ui: &mut egui::Ui) {
        ui.heading("Configurações");
        ui.add_space(6.0);
        ui.label(
            RichText::new("Pastas da biblioteca")
                .size(19.0)
                .color(Color32::WHITE),
        );
        ui.label(
            RichText::new(
                "Coloque aqui seus homebrews (.nro) e os dumps que você mesmo fez do seu console \
                 (.nsp/.xci). O emulador não inclui nem baixa jogos comerciais, chaves ou firmware.",
            )
            .color(MUTED),
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.new_folder)
                    .hint_text("caminho da pasta, ex.: C:\\Jogos\\Switch")
                    .desired_width(420.0),
            );
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if ui.button("Adicionar pasta").clicked() || enter {
                let p = PathBuf::from(self.new_folder.trim());
                if self.new_folder.trim().is_empty() {
                } else if !p.is_dir() {
                    self.notify(format!("Pasta não encontrada: {}", p.display()));
                } else if self.cfg.add_folder(p) {
                    self.save();
                    self.rescan();
                    self.new_folder.clear();
                    self.notify(format!("Biblioteca atualizada: {} itens", self.games.len()));
                }
            }
        });
        ui.add_space(14.0);
        if self.cfg.folders.is_empty() {
            ui.label(RichText::new("Nenhuma pasta configurada.").color(MUTED));
        }
        let folders = self.cfg.folders.clone();
        for (i, f) in folders.iter().enumerate() {
            let count = self.games.iter().filter(|g| g.path.starts_with(f)).count();
            let missing = !Path::new(f).is_dir();
            let r = list_row(ui, i == self.sel_folder, 0.0, |ui| {
                ui.label(RichText::new(f.display().to_string()).color(Color32::WHITE));
                let info = if missing {
                    "pasta não encontrada".to_string()
                } else {
                    format!("{count} itens")
                };
                ui.label(RichText::new(info).color(MUTED));
            });
            if r.clicked() {
                self.sel_folder = i;
            }
            ui.add_space(6.0);
        }
        ui.add_space(20.0);
        ui.label(RichText::new("Controle").size(19.0).color(Color32::WHITE));
        ui.label(
            RichText::new(
                "Xbox One: direcional ou analógico esquerdo movem, A abre, B volta, X remove, \
                 Y recarrega, LB/RB trocam de aba, View alterna tela cheia. \
                 Teclado: setas, Enter, Esc, Q/E, Delete, F5, F11.",
            )
            .color(MUTED),
        );
        if let Some(p) = &self.cfg_path {
            ui.add_space(12.0);
            ui.label(
                RichText::new(format!("Configuração salva em {}", p.display()))
                    .small()
                    .color(MUTED),
            );
        }
    }

    fn detail_modal(&mut self, ctx: &egui::Context) {
        let Some(i) = self.detail else { return };
        let Some(game) = self.games.get(i).cloned() else {
            self.detail = None;
            return;
        };
        let tex = self.icon(ctx, i);
        let mut close = false;
        let mut play = false;
        let resp = egui::Modal::new(egui::Id::unique("detalhes"))
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(28),
            )
            .show(ctx, |ui| {
                ui.set_width(720.0);
                // Com a tela do jogo aberta, o cabeçalho fica compacto para tudo caber.
                let compact = self.screen.is_some() && self.play.is_some();
                let icon_size = if compact { 72.0 } else { 220.0 };
                ui.horizontal_top(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(icon_size), Sense::hover());
                    draw_icon(ui, rect, &game, tex.as_ref());
                    ui.add_space(20.0);
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(&game.title)
                                .size(28.0)
                                .strong()
                                .color(Color32::WHITE),
                        );
                        if let Some(a) = &game.author {
                            ui.label(RichText::new(a).color(MUTED));
                        }
                        if !compact {
                            ui.add_space(8.0);
                            ui.label(format!("Tipo: {}", game.kind.label()));
                            if let Some(v) = &game.version {
                                ui.label(format!("Versão: {v}"));
                            }
                            ui.label(
                                RichText::new(game.path.display().to_string())
                                    .small()
                                    .color(MUTED),
                            );
                            if let Some(n) = &game.note {
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(n).color(Color32::from_rgb(0xF0, 0xAD, 0x4E)),
                                );
                            }
                        }
                        ui.add_space(if compact { 6.0 } else { 16.0 });
                        ui.horizontal(|ui| {
                            let jogar = egui::Button::new(
                                RichText::new("  Jogar  ").size(20.0).color(Color32::WHITE),
                            )
                            .fill(ACCENT)
                            .corner_radius(CornerRadius::same(10));
                            play = ui.add(jogar).clicked();
                            close = ui.button("Voltar").clicked();
                        });
                    });
                });
                if let Some(tex) = &self.screen
                    && self.play.is_some()
                {
                    ui.add_space(14.0);
                    let size = tex.size_vec2();
                    let scale = (ui.available_width() / size.x).min(300.0 / size.y);
                    ui.vertical_centered(|ui| {
                        ui.add(egui::Image::from_texture(tex).fit_to_exact_size(size * scale));
                    });
                }
                match &self.play {
                    None => {}
                    Some(PlayState::Running(_)) => {
                        ui.add_space(18.0);
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Executando no emulador...");
                        });
                    }
                    Some(PlayState::Done(LaunchOutcome::Ran(r))) => {
                        ui.add_space(18.0);
                        ui.separator();
                        let (color, title) = if r.success {
                            (Color32::from_rgb(0x5C, 0xD6, 0x7A), "Executado")
                        } else {
                            (Color32::from_rgb(0xF0, 0xAD, 0x4E), "Parou")
                        };
                        ui.label(RichText::new(format!("{title}: {}", r.stop)).color(color));
                        ui.label(
                            RichText::new(format!("{} instruções executadas", r.instructions))
                                .small()
                                .color(MUTED),
                        );
                        ui.add_space(6.0);
                        ui.label(RichText::new("Console (svcOutputDebugString)").color(MUTED));
                        egui::Frame::new()
                            .fill(Color32::from_rgb(0x0C, 0x0E, 0x12))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(12)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                egui::ScrollArea::vertical()
                                    .max_height(if compact { 130.0 } else { 240.0 })
                                    .stick_to_bottom(true)
                                    .show(ui, |ui| {
                                        let text = if r.output.is_empty() {
                                            "(o programa não imprimiu nada)"
                                        } else {
                                            r.output.as_str()
                                        };
                                        ui.label(
                                            RichText::new(text)
                                                .monospace()
                                                .size(14.0)
                                                .color(Color32::from_rgb(0xD8, 0xDE, 0xE9)),
                                        );
                                    });
                            });
                    }
                    Some(PlayState::Done(LaunchOutcome::Unsupported { reason, missing })) => {
                        ui.add_space(18.0);
                        ui.separator();
                        ui.label(RichText::new(reason).color(Color32::from_rgb(0xF0, 0xAD, 0x4E)));
                        ui.label(RichText::new("O que falta no emulador:").color(MUTED));
                        for m in missing {
                            ui.label(format!("  • {m}"));
                        }
                    }
                }
            });
        if play {
            self.start_play(i, ctx);
        }
        if close || resp.should_close() {
            self.detail = None;
            self.play = None;
        }
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("switch-emu")
            .with_inner_size([1280.0, 760.0])
            .with_min_inner_size([720.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "switch-emu",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}
