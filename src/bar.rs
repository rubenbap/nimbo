//! O que se vê: a dock, a barra de menus, o Control Center e os avisos, tudo em
//! vidro. O compositor do Windows desfoca, anima e mistura; aqui só se pinta o
//! conteúdo quando ele muda.
//!
//! As medidas são em píxeis lógicos até ao momento de falar com o compositor.

use crate::config::Config;
use crate::dates;
use crate::icons::IconImage;
use crate::find::Find;
use crate::model::{Item, Tray, TRASH};
use crate::platform::{self, Player, Song};
use crate::pods::Pods;
use crate::quick::{Order, State};
use crate::weather::Weather;
use smooth_compose::glass::{fade, Backdrop, Glass, GlassStyle, Shape};
use smooth_compose::parts::{glide, Lens, Wave};
use smooth_compose::play::{bloom, hop, Away, Carrier};
use smooth_compose::{Align, Bitmap, Gfx, Layer, Painter, TextStyle};
use smooth_motion::Motion;
use smooth_shapes::color::{accent, rgb, Color, Palette};
use smooth_shapes::{rect, Rect};
use std::collections::HashMap;
use std::f32::consts::{PI, TAU};
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::{h, Interface, Result, HSTRING};
use windows::UI::Composition::{ContainerVisual, Visual};
use windows_numerics::{Vector2, Vector3};

/// Altura da barra de menus.
pub const TOP: f32 = 28.0;
pub const START: &str = "nimbo:iniciar";
/// O logótipo numa só cor, para a barra de menus.
const MONO: &str = "nimbo:mono";
/// Margem interior da dock.
const PAD: f32 = 8.0;
const PANEL: f32 = 324.0;
/// Largura do calendário e lado de cada dia.
/// Largura da pesquisa, altura da caixa de texto e de cada resultado.
const FIND: f32 = 620.0;
const FIELD: f32 = 58.0;
const HIT: f32 = 46.0;
/// Quantas apps em segundo plano cabem na barra; as outras ficam num menu.
const TRAY: usize = 5;
const MONTH: f32 = 292.0;
const DAY: f32 = 38.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Start,
    App(usize),
    Load,
    Music(PlayerKey),
    Control,
    Calendar,
    Search,
    /// Um resultado da pesquisa.
    Hit(usize),
    /// Uma app em segundo plano.
    Tray(usize),
    /// O tempo, na barra: abre também o calendário.
    Weather,
    /// Andar estes meses no calendário; 0 volta ao de hoje.
    Turn(i32),
    Order(Order),
    Slide(Slider),
    Open(&'static str),
    Lock,
    /// Um título da barra de menus.
    Menu(Menu),
    /// Botão da janela da frente: 0 fecha, 1 minimiza, 2 maximiza.
    Light(u8),
    /// Uma linha de um menu aberto.
    Do(Do),
    /// Fundo de um painel: apanha o clique e não faz nada.
    Nothing,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Menu {
    Nimbo,
    /// A app que está à frente.
    Front,
    Window,
    /// Apps em segundo plano: uma, ou as que não couberam.
    Tray(Option<usize>),
    /// Botão direito na dock; `None` fora de um ícone.
    Dock(Option<usize>),
}
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Launch(String),
    Close(Vec<isize>),
    Focus(isize),
    /// Minimizar estas janelas.
    Hide(Vec<isize>),
    Unhide(Vec<isize>),
    /// Mostrar o ficheiro na pasta onde está.
    Reveal(String),
    Maximize(isize),
    /// Metade do ecrã: a da direita, se for verdade.
    Half(isize, bool),
    Lock,
    PowerOff,
    Config,
    /// O do Windows, sem a Nimbo o trocar pelo dela.
    WindowsExplorer,
    Taskbar,
    EmptyTrash,
    Search,
    /// Fixar na dock (pela chave), ou deixar de fixar.
    Pin(String, bool),
    ResetDock,
    /// Procurar uma versão nova, ou instalar a que se encontrou.
    CheckUpdate,
    Update,
    /// Passar a abrir com o Windows, ou deixar.
    Startup(bool),
    /// Pedir ao Windows que deixe o Win+E para a Nimbo.
    WinE(bool),
    Restart,
    Quit,
}
enum Row {
    Line,
    /// Cabeçalho com o ícone da app (pela chave), o nome e uma nota.
    Head(String, String, String),
    Item(Entry),
}
struct Entry {
    glyph: char,
    text: String,
    /// Atalho do Windows que faz o mesmo.
    hint: &'static str,
    act: Do,
    /// Imagem, em vez do símbolo.
    picture: Option<String>,
}
impl Row {
    fn height(&self) -> f32 {
        match self {
            Row::Line => 11.0,
            Row::Head(..) => 46.0,
            Row::Item(_) => 28.0,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlayerKey {
    Toggle,
    Next,
    Previous,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Slider {
    Volume,
    Brightness,
}
impl From<PlayerKey> for Player {
    fn from(k: PlayerKey) -> Player {
        match k {
            PlayerKey::Toggle => Player::Toggle,
            PlayerKey::Next => Player::Next,
            PlayerKey::Previous => Player::Previous,
        }
    }
}

/// Um vidro com o seu conteúdo pintado, preso ao topo ou ao fundo.
struct Sheet {
    glass: Glass,
    holder: ContainerVisual,
    layer: Layer,
    at: Rect,
}

struct Icon {
    /// Desliza ao longo da dock.
    outer: ContainerVisual,
    /// Salta ao abrir. Entre os dois está a parte que cresce sob o rato.
    inner: ContainerVisual,
    art: Layer,
    dot: Layer,
    dot_state: Option<Dot>,
}

#[derive(Clone, Copy, PartialEq)]
enum Dot {
    None,
    Open,
    Active,
    Wants,
}

/// Um ícone da dock preso ao rato.
struct Drag {
    key: String,
    from: (f32, f32),
    /// Já se afastou o bastante para não ser um clique.
    moving: bool,
    to: usize,
    /// Fora da dock: largar aqui tira-o.
    out: bool,
}

pub struct Bar {
    gfx: Rc<Gfx>,
    pub root: ContainerVisual,
    cfg: Config,
    k: f32,
    size: (f32, f32),
    /// Onde acaba o ecrã para a dock (acima da taskbar, se ela se vir).
    floor: f32,
    motion: Motion,
    colors: Palette,
    top: Sheet,
    /// Processador e memória, à parte: mudam sempre, e o resto da barra não.
    meters: Layer,
    menu: Sheet,
    /// Botões do Mac na janela da frente: janela, sítio e cor de fundo.
    lights: Layer,
    lights_on: Option<(isize, Rect, Color)>,
    lights_hot: bool,
    menu_open: Option<(Menu, f32)>,
    menu_rows: Vec<Row>,
    menu_hot: Option<usize>,
    /// A taskbar do Windows está escondida (para o texto do menu).
    pub alone: bool,
    /// O Windows foi avisado para não usar o Win+E.
    pub win_e: bool,
    dock: Sheet,
    dock_carrier: Carrier,
    panel: Sheet,
    pods: Sheet,
    /// Noutro ecrã pode só haver a barra de menus.
    has_dock: bool,
    drag: Option<Drag>,
    search_spots: Vec<(Rect, usize)>,
    search: Sheet,
    tray: Vec<Tray>,
    /// Atalho da pesquisa, se houver algum livre.
    pub search_hint: &'static str,
    /// A dock foi arrumada à mão.
    pub arranged: bool,
    /// Versão nova à espera.
    pub news: Option<String>,
    /// O calendário e o mês que mostra.
    month: Sheet,
    month_at: (i32, u32),
    weather: Option<Weather>,
    /// Está-se a mudar o som com a roda: a etiqueta diz quanto.
    rolled: bool,
    label: Sheet,
    ready: bool,
    /// O que a etiqueta diz e sobre que sítio.
    label_for: Option<(String, i32)>,
    lens: Lens,
    /// Ícones por cima do vidro; a origem é o canto da dock em repouso.
    shelf: ContainerVisual,
    icons: HashMap<String, Icon>,
    pictures: HashMap<String, Rc<Bitmap>>,
    items: Vec<Item>,
    song: Option<Song>,
    wave: Option<Wave>,
    time: (String, String),
    load: (f32, f32),
    quick: State,
    pods_news: Option<(Pods, Instant)>,
    active: isize,
    wants: Vec<isize>,
    /// Do que está por cima para o que está por baixo.
    spots: Vec<(Rect, Action)>,
    pressed: Option<Action>,
    sliding: Option<(Slider, Rect)>,
    wide: bool,
    blooms: Vec<(ContainerVisual, ContainerVisual, Instant)>,
}

fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}
fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}
fn text(size: f32, weight: u16, align: Align, color: Color) -> TextStyle {
    TextStyle { size, weight, align, color, wrap: false }
}

/// O vidro do macOS: claro, pouco opaco e com a aresta de cima a brilhar.
fn glassy(mut p: Palette, strength: f32, body: f32) -> Palette {
    let s = (strength + body).min(0.95);
    if p.dark {
        p.tint = (rgb(0x4a4a55).alpha(s), rgb(0x1c1c24).alpha(s));
        p.rim = Color::WHITE.alpha(0.42);
        p.card = Color::WHITE.alpha(0.10);
        p.track = Color::WHITE.alpha(0.16);
    } else {
        p.tint = (Color::WHITE.alpha((s + 0.3).min(0.95)), rgb(0xe9e9f2).alpha((s + 0.2).min(0.95)));
        p.rim = Color::WHITE.alpha(0.95);
    }
    p
}

impl Bar {
    pub fn new(gfx: Rc<Gfx>, cfg: Config, (w, h): (f32, f32), k: f32, has_dock: bool) -> Result<Bar> {
        let dark = match cfg.theme.as_str() {
            "claro" => false,
            "auto" => platform::windows_is_dark(),
            _ => true,
        };
        let tone = platform::wallpaper()
            .and_then(|mut i| {
                i.bgra.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
                accent(&i.bgra)
            })
            .unwrap_or(rgb(0xb58cff));
        let colors = glassy(Palette::new(dark, tone, 0.6), cfg.glass, 0.0);
        // Os painéis têm texto: precisam de mais corpo para se lerem.
        let solid = glassy(colors, cfg.glass, 0.28);
        let motion = Motion { reduced: platform::reduced_motion(), ..Default::default() };
        let back = if platform::transparency() { Backdrop::Live } else { Backdrop::Solid };
        let style = GlassStyle::new(&gfx, back, k, if dark { 0.6 } else { 0.35 })?;

        let c = &gfx.compositor;
        let root = c.CreateContainerVisual()?;
        root.SetSize(v2(w, h))?;
        let sheet = |anchor: (f32, f32), p: &Palette| -> Result<Sheet> {
            let glass = Glass::new(&gfx, (w, h))?;
            glass.set_anchor(anchor.0, anchor.1)?;
            glass.style(&style, p)?;
            let holder = c.CreateContainerVisual()?;
            glass.content.Children()?.InsertAtTop(&holder)?;
            let layer = gfx.layer()?;
            holder.Children()?.InsertAtTop(&layer.visual)?;
            Ok(Sheet { glass, holder, layer, at: Rect::default() })
        };
        // A barra de menus não tem aresta nem sombra: é só o fundo desfocado.
        let mut strip = colors;
        strip.rim = strip.rim.alpha(0.0);
        let base = if dark { rgb(0x16161c) } else { Color::WHITE };
        strip.tint = (base.alpha(if dark { 0.28 } else { 0.4 }), base.alpha(if dark { 0.28 } else { 0.4 }));
        let flat = GlassStyle::new(&gfx, style.backdrop.clone(), k, 0.0)?;
        let top = sheet((0.5, 0.0), &colors)?;
        top.glass.style(&flat, &strip)?;
        let meters = gfx.layer()?;
        top.holder.Children()?.InsertAtTop(&meters.visual)?;
        let menu = sheet((0.0, 0.0), &solid)?;
        let dock = sheet((0.0, 1.0), &colors)?;
        let (label, panel, pods) = (sheet((0.5, 1.0), &solid)?, sheet((1.0, 0.0), &solid)?, sheet((1.0, 0.0), &solid)?);
        let month = sheet((1.0, 0.0), &solid)?;
        // Lê-se por cima de qualquer coisa: é o vidro mais encorpado.
        let search = sheet((0.5, 0.0), &glassy(colors, cfg.glass, 0.42))?;
        let shelf = c.CreateContainerVisual()?;
        let dock_carrier = Carrier::new(&gfx, &dock.glass)?;
        // Fora do vidro, para continuarem à vista quando ele está desligado.
        dock_carrier.visual.Children()?.InsertAtTop(&shelf)?;
        let kids = root.Children()?;
        // Por baixo de tudo o resto da Nimbo.
        let lights = gfx.layer()?;
        lights.visual.SetIsVisible(false)?;
        kids.InsertAtTop(&lights.visual)?;
        for v in [&dock_carrier.visual, &top.glass.root, &label.glass.root, &pods.glass.root, &panel.glass.root, &month.glass.root, &menu.glass.root, &search.glass.root] {
            kids.InsertAtTop(v)?;
        }
        dock_carrier.stow()?;

        let mut bar = Bar {
            lens: Lens::new(&gfx)?,
            root,
            cfg,
            k,
            size: (w / k, h / k),
            floor: h / k,
            motion,
            colors,
            top,
            meters,
            menu,
            lights,
            lights_on: None,
            lights_hot: false,
            menu_open: None,
            menu_rows: vec![],
            menu_hot: None,
            alone: false,
            win_e: false,
            dock,
            dock_carrier,
            panel,
            pods,
            month,
            has_dock,
            drag: None,
            search_spots: vec![],
            search,
            tray: vec![],
            search_hint: "",
            arranged: false,
            news: None,
            month_at: (2000, 1),
            weather: None,
            rolled: false,
            label,
            ready: false,
            label_for: None,
            shelf,
            icons: HashMap::new(),
            pictures: HashMap::new(),
            items: vec![],
            song: None,
            wave: None,
            time: platform::clock(),
            load: (0.0, 0.0),
            quick: State::default(),
            pods_news: None,
            active: 0,
            wants: vec![],
            spots: vec![],
            pressed: None,
            sliding: None,
            wide: false,
            blooms: vec![],
            gfx,
        };
        let logo = include_bytes!("../assets/nimbo-96.bgra").to_vec();
        let ink = colors.text;
        let mono = logo.chunks_exact(4).flat_map(|p| [ink.b, ink.g, ink.r, 1.0].map(|c| (c * p[3] as f32).round() as u8)).collect();
        bar.pictures.insert(MONO.into(), Bitmap::new(96, 96, mono));
        bar.pictures.insert(START.into(), Bitmap::new(96, 96, logo));
        let files = include_bytes!("../assets/ficheiros-96.bgra").to_vec();
        bar.pictures.insert(crate::model::FILES.into(), Bitmap::new(96, 96, files));
        Ok(bar)
    }

    /// O maior tamanho a que um ícone se vê, em píxeis.
    pub fn largest_icon(&self) -> f32 {
        self.art() * self.cfg.hover_zoom * self.k
    }
    pub fn trim(&self) {
        self.gfx.trim();
    }

    fn cell(&self) -> f32 {
        (self.cfg.dock_height * 0.84).round()
    }
    fn art(&self) -> f32 {
        (self.cfg.dock_height * 0.7).round()
    }
    /// Até onde chega a ampliação, para cada lado do rato.
    fn reach(&self) -> f32 {
        self.cell() * 2.6
    }
    /// Quanto se afasta do rato o que está à distância `d` dele. É a soma do que
    /// cresceram os ícones pelo meio, por isso nunca se sobrepõem.
    fn spread(&self, d: f32) -> f32 {
        let r = self.reach();
        let d = d.clamp(-r, r);
        (self.cfg.hover_zoom - 1.0) * (d / 2.0 + r / TAU * (PI * d / r).sin())
    }

    fn px(&self, r: Rect) -> Rect {
        let r = r.scale(self.k);
        rect(r.x.round(), r.y.round(), r.w.round(), r.h.round())
    }

    pub fn set_floor(&mut self, y: f32) -> Result<()> {
        self.floor = y / self.k;
        self.layout()
    }

    pub fn layout(&mut self) -> Result<()> {
        let (m, k, first) = (self.motion, self.k, !std::mem::replace(&mut self.ready, true));
        let h = self.cfg.dock_height;
        let w = PAD * 2.0 + self.cell() * (self.items.len() + 1) as f32;
        self.dock.at = rect(((self.size.0 - w) / 2.0).round(), self.floor - self.cfg.bottom_margin - h, w, h);
        let d = self.px(self.dock.at);
        let spring = m.panel().filter(|_| !first);
        self.dock.glass.move_to(Shape { rect: d, radius: h * 0.36 * k }, spring)?;
        glide(&self.shelf, d.x, d.y, spring)?;
        if first {
            self.top.at = rect(0.0, 0.0, self.size.0, TOP);
            let t = self.px(self.top.at);
            self.top.glass.pin(&self.top.holder, t.w, t.h)?;
            self.top.glass.move_to(Shape { rect: t, radius: 0.5 }, None)?;
            self.top.glass.pop_in((t.cx(), 0.0), m.content_in())?;
            if self.cfg.dock_background && self.has_dock {
                self.dock.glass.show()?;
            }
            if self.has_dock {
                self.dock_carrier.enter(Away { x: 0.0, y: h * k * 1.6, scale: 0.9 }, m.emerge(0.5), Duration::from_millis(80), m.content_in())?;
            }
        }
        self.paint_apps()?;
        self.refresh_top()?;
        self.paint_panel()
    }

    /// Tudo o que se pode clicar.
    fn find_spots(&mut self) -> Result<()> {
        let mut v = vec![];
        if self.search_open() {
            v.extend(self.search_spots.iter().map(|(r, n)| (r.offset(self.search.at.x, self.search.at.y), Action::Hit(*n))));
            v.push((self.search.at, Action::Nothing));
        }
        if self.menu_open.is_some() {
            let m = self.menu.at;
            v.extend(self.menu_places().into_iter().filter_map(|(r, i)| match &self.menu_rows[i] {
                Row::Item(e) => Some((r.offset(m.x, m.y), Action::Do(e.act.clone()))),
                _ => None,
            }));
            v.push((m, Action::Nothing));
        }
        if self.panel_open() {
            v.extend(self.panel_parts().into_iter().map(|(r, a)| (r.offset(self.panel.at.x, self.panel.at.y), a)));
            v.push((self.panel.at, Action::Nothing));
        }
        if self.month_open() {
            v.extend(self.month_parts().into_iter().map(|(r, a)| (r.offset(self.month.at.x, self.month.at.y), a)));
            v.push((self.month.at, Action::Nothing));
        }
        v.extend(self.top_parts().into_iter().map(|p| (p.at, p.act)));
        v.push((self.top.at, Action::Nothing));
        let (a, cell) = (self.dock.at, self.cell());
        // Até ao fundo do ecrã: atirar o rato para baixo também acerta.
        let tall = self.floor - a.y;
        if self.has_dock {
            v.push((rect(a.x, a.y, PAD + cell, tall), Action::Start));
        }
        for n in 0..if self.has_dock { self.items.len() } else { 0 } {
            v.push((rect(a.x + self.icon_x(n + 1), a.y, cell, tall), Action::App(n)));
        }
        if let Some((_, r, _)) = self.lights_on {
            let each = 20.0;
            for i in 0..3u8 {
                v.push((rect(r.right() - 72.0 + each * i as f32, r.y, each, r.h), Action::Light(i)));
            }
            v.push((r, Action::Nothing));
        }
        self.spots = v;
        Ok(())
    }
    /// Posição do ícone `n` na dock; o 0 é o botão Iniciar.
    fn icon_x(&self, n: usize) -> f32 {
        PAD + self.cell() * n as f32
    }

    /// As zonas que recebem o rato, em píxeis da janela.
    pub fn solid(&self) -> Vec<Rect> {
        // Com algo aberto, um clique fora serve para o fechar.
        if self.anything_open() {
            return vec![rect(0.0, 0.0, self.size.0, self.size.1).scale(self.k)];
        }
        let more = if self.wide { self.spread(self.reach()) } else { 0.0 };
        let d = self.dock.at;
        let mut v = vec![self.top.at.scale(self.k)];
        if self.has_dock {
            v.push(rect(d.x - more, d.y, d.w + more * 2.0, self.floor - d.y).scale(self.k));
        }
        v.extend(self.lights_on.map(|l| l.1.scale(self.k)));
        v
    }

    // ---- Barra de menus ----

    fn volume_glyph(&self) -> char {
        match self.quick.volume {
            _ if self.quick.muted => '\u{E74F}',
            v if v < 0.01 => '\u{E992}',
            v if v < 0.34 => '\u{E993}',
            v if v < 0.67 => '\u{E994}',
            _ => '\u{E995}',
        }
    }

    /// Como no macOS: a app que está à frente. No ambiente de trabalho, os Ficheiros.
    fn front(&self) -> Option<&Item> {
        self.items.iter().find(|i| i.wins.contains(&self.active))
    }
    fn front_name(&self) -> String {
        self.front().map_or("Ficheiros".into(), |i| i.name.chars().take(32).collect())
    }

    /// Num ecrã estreito tapavam os menus da esquerda: vão todas para o menu.
    fn tray_shown(&self) -> usize {
        if self.size.0 < 1400.0 { 0 } else { TRAY }
    }
    fn top_parts(&self) -> Vec<Part> {
        let sh = &self.gfx.shared;
        let wide = |t: &str, s, w| sh.measure(t, s, w, None).0.ceil();
        let part = |x: f32, w: f32, act: Action, look: Look| Part { at: rect(x, 0.0, w, TOP), act, look };
        // Esquerda: logótipo, app da frente e o menu da janela.
        let mut v = vec![part(8.0, 36.0, Action::Menu(Menu::Nimbo), Look::Logo)];
        let mut x = 46.0;
        let mut titles = vec![(self.front_name(), 700, Menu::Front)];
        if self.front().is_some() {
            titles.push(("Janela".into(), 500, Menu::Window));
        }
        for (t, weight, m) in titles {
            let w = wide(&t, 13.0, weight) + 20.0;
            v.push(part(x, w, Action::Menu(m), Look::Text(t, weight)));
            x += w;
        }
        // Direita, da ponta para o meio.
        let mut x = self.size.0 - 8.0;
        let mut put = |w: f32, act: Action, look: Look| {
            x -= w;
            v.push(part(x, w, act, look));
        };
        let when = format!("{}  {}", self.time.0, self.time.1);
        put(wide(&when, 13.0, 500) + 16.0, Action::Calendar, Look::Text(when, 500));
        if let Some(t) = &self.weather {
            let t = format!("{} {}°", t.symbol, t.degrees);
            put(wide(&t, 13.0, 500) + 16.0, Action::Weather, Look::Text(t, 500));
        }
        put(34.0, Action::Control, Look::Glyph('\u{E9E9}'));
        if self.cfg.search {
            put(32.0, Action::Search, Look::Glyph('\u{E721}'));
        }
        put(32.0, Action::Order(Order::Mute), Look::Glyph(self.volume_glyph()));
        let net = if self.quick.wifi == Some(true) { '\u{E701}' } else { '\u{E839}' };
        put(32.0, Action::Open("ms-settings:network"), Look::Glyph(net));
        if let Some((l, plugged)) = platform::battery() {
            let col = if plugged { self.colors.good } else if l < 0.2 { self.colors.bad } else { self.colors.accent };
            put(62.0, Action::Open("ms-settings:batterysaver"), Look::Ring('\u{E945}', l, col));
        }
        let shown = self.tray_shown();
        if self.tray.len() > shown {
            put(26.0, Action::Menu(Menu::Tray(None)), Look::Glyph('\u{E70D}'));
        }
        for (n, t) in self.tray.iter().take(shown).enumerate().rev() {
            put(28.0, Action::Tray(n), Look::Picture(t.key.clone()));
        }
        if self.cfg.show_system {
            let hot = |v: f32| if v > 0.9 { self.colors.bad } else { self.colors.accent };
            put(60.0, Action::Load, Look::Ring('\u{EEA0}', self.load.1, hot(self.load.1)));
            put(60.0, Action::Load, Look::Ring('\u{E950}', self.load.0, hot(self.load.0)));
        }
        if let Some(s) = self.song.as_ref().filter(|_| self.cfg.show_music) {
            put(28.0, Action::Music(PlayerKey::Next), Look::Glyph('\u{E893}'));
            put(28.0, Action::Music(PlayerKey::Toggle), Look::Glyph(if s.playing { '\u{E769}' } else { '\u{E768}' }));
            put(28.0, Action::Music(PlayerKey::Previous), Look::Glyph('\u{E892}'));
            let t = if s.artist.is_empty() { s.title.clone() } else { format!("{} — {}", s.title, s.artist) };
            put(wide(&t, 12.5, 500).min(240.0) + 38.0, Action::Control, Look::Song(t));
        }
        v
    }

    fn paint_top(&mut self) -> Result<()> {
        let (p, k, open) = (self.colors, self.k, self.menu_open);
        let parts = self.top_parts();
        let logo = self.pictures.get(MONO).cloned();
        let news = self.news.is_some();
        self.top.layer.paint(self.size.0, TOP, k, |d| {
            for part in &parts {
                let r = part.at;
                // O título do menu aberto fica realçado.
                let lit = matches!((&part.act, open), (Action::Menu(m), Some((o, _))) if *m == o)
                    || (part.act == Action::Control && matches!(part.look, Look::Glyph(_)) && self.panel_open())
                    || (part.act == Action::Calendar && self.month_open());
                if lit {
                    d.fill(r.inset(1.0, 3.0), 5.0, p.text.alpha(0.2));
                }
                match &part.look {
                    Look::Logo => {
                        if let Some(b) = &logo {
                            d.image_fit(b, r.center(16.0, 16.0), 1.0);
                        }
                        if news {
                            d.circle(r.cx() + 9.0, r.cy() - 6.0, 3.0, p.accent);
                        }
                    }
                    Look::Text(t, weight) => d.text(t, r, text(13.0, *weight, Align::Center, p.text)),
                    Look::Glyph(g) => d.icon(*g, r, 14.0, p.text),
                    Look::Picture(key) => match self.pictures.get(key) {
                        Some(b) => d.image_fit(b, r.center(17.0, 17.0), 1.0),
                        None => d.icon('\u{E71D}', r, 13.0, p.dim),
                    },
                    // Os medidores têm a camada deles.
                    Look::Ring(..) if part.act == Action::Load => {}
                    Look::Ring(g, v, col) => gauge(d, r, *g, *v, *col, &p),
                    Look::Song(t) => d.text(t, rect(r.x + 28.0, 0.0, r.w - 34.0, TOP), text(12.5, 500, Align::Left, p.text)),
                }
            }
        })?;
        self.paint_meters(&parts)?;
        let song = parts.iter().find(|p| matches!(p.look, Look::Song(_)));
        if self.wave.is_none() && song.is_some() {
            let w = Wave::new(&self.gfx, rect(0.0, 0.0, 15.0 * k, 12.0 * k), p.accent)?;
            self.top.holder.Children()?.InsertAtTop(&w.visual)?;
            self.wave = Some(w);
        }
        if let Some(w) = &self.wave {
            w.visual.SetIsVisible(song.is_some())?;
            if let Some(s) = song {
                w.visual.SetOffset(v3(((s.at.x + 7.0) * k).round(), ((TOP - 12.0) / 2.0 * k).round()))?;
            }
        }
        Ok(())
    }
    fn paint_meters(&self, parts: &[Part]) -> Result<()> {
        let mine: Vec<&Part> = parts.iter().filter(|p| p.act == Action::Load).collect();
        self.meters.visual.SetIsVisible(!mine.is_empty())?;
        let Some(x) = mine.iter().map(|p| p.at.x).min_by(f32::total_cmp) else { return Ok(()) };
        let w = mine.iter().map(|p| p.at.w).sum();
        let p = self.colors;
        self.meters.paint(w, TOP, self.k, |d| {
            for part in &mine {
                if let Look::Ring(g, v, col) = part.look {
                    gauge(d, part.at.offset(-x, 0.0), g, v, col, &p);
                }
            }
        })?;
        self.meters.visual.SetOffset(v3((x * self.k).round(), 0.0))
    }
    fn refresh_top(&mut self) -> Result<()> {
        self.paint_top()?;
        self.find_spots()
    }

    /// Barrinhas a dançar enquanto há música (decorativas: não medem o som).
    pub fn dance(&self, step: u32) -> Result<()> {
        let Some(w) = &self.wave else { return Ok(()) };
        let mut v = [0.0f32; 5];
        if self.dancing() {
            for (i, l) in v.iter_mut().enumerate() {
                let t = step as f32 * 0.9 + i as f32 * 1.7;
                *l = 0.45 + 0.3 * t.sin() + 0.2 * (t * 1.63).cos();
            }
        }
        // Curto, com pausa a seguir: enquanto algo anima, a placa gráfica não descansa.
        w.set(&v, Duration::from_millis(170))
    }
    pub fn dancing(&self) -> bool {
        self.cfg.show_music && self.song.as_ref().is_some_and(|s| s.playing)
    }

    // ---- Botões das janelas ----

    /// Põe, muda ou tira os botões do Mac. Devolve se a zona do rato mudou.
    pub fn set_lights(&mut self, to: Option<(isize, Rect, Color)>) -> Result<bool> {
        if to == self.lights_on {
            return Ok(false);
        }
        self.lights_on = to;
        self.lights_hot = false;
        self.paint_lights()?;
        self.find_spots()?;
        Ok(true)
    }
    pub fn lights(&self) -> Option<(isize, Rect, Color)> {
        self.lights_on
    }
    fn paint_lights(&self) -> Result<()> {
        self.lights.visual.SetIsVisible(self.lights_on.is_some())?;
        let Some((_, r, back)) = self.lights_on else { return Ok(()) };
        self.lights.paint(r.w, r.h, self.k, |d| {
            d.fill(d.area(), 0.0, back);
            for (i, (col, glyph)) in [(0xff5f57, '\u{E8BB}'), (0xfebc2e, '\u{E921}'), (0x28c840, '\u{E922}')].into_iter().enumerate() {
                let (x, y) = (r.w - 62.0 + 20.0 * i as f32, r.h / 2.0);
                d.circle(x, y, 6.5, rgb(col));
                if self.lights_hot {
                    d.icon(glyph, rect(x - 7.0, y - 7.0, 14.0, 14.0), 6.5, Color::BLACK.alpha(0.65));
                }
            }
        })?;
        let r = r.scale(self.k);
        self.lights.visual.SetOffset(v3(r.x.round(), r.y.round()))
    }

    // ---- Menus ----

    pub fn anything_open(&self) -> bool {
        self.panel_open() || self.month_open() || self.search_open() || self.menu_open.is_some()
    }
    pub fn close_all(&mut self) -> Result<()> {
        self.close_menu()?;
        self.open_panel(false)?;
        self.open_month(false)?;
        self.close_search()?;
        self.refresh_top()
    }
    fn close_menu(&mut self) -> Result<()> {
        self.menu_hot = None;
        if self.menu_open.take().is_some() {
            self.menu.glass.pop_out(self.motion.content_out())?;
        }
        Ok(())
    }

    fn rows(&self, m: Menu) -> Vec<Row> {
        let key = |glyph: char, text: &str, hint: &'static str, act: Do| Row::Item(Entry { glyph, text: text.into(), hint, act, picture: None });
        let item = |glyph: char, text: &str, act: Do| key(glyph, text, "", act);
        let open = |target: &str| Do::Launch(target.into());
        let mine = || {
            let starts = crate::startup::enabled();
            let bar = if self.alone { "Mostrar a taskbar do Windows" } else { "Esconder a taskbar do Windows" };
            vec![
                item('\u{E70F}', "Configuração da Nimbo…", Do::Config),
                item(if starts { '\u{E73E}' } else { '\u{E7E8}' }, "Abrir com o Windows", Do::Startup(!starts)),
                item(if self.win_e { '\u{E73E}' } else { '\u{E92E}' }, "Win+E direto", Do::WinE(!self.win_e)),
                item('\u{E90E}', bar, Do::Taskbar),
                match &self.news {
                    Some(v) => item('\u{E896}', &format!("Atualizar para a {v}"), Do::Update),
                    None => item('\u{E895}', "Procurar atualizações…", Do::CheckUpdate),
                },
                item('\u{E72C}', "Reiniciar a Nimbo", Do::Restart),
                item('\u{E711}', "Sair da Nimbo", Do::Quit),
            ]
        };
        let of_app = |i: &Item| {
            let name: String = i.name.chars().take(28).collect();
            let note = match i.wins.len() {
                0 => "Fechada".into(),
                1 => "1 janela aberta".into(),
                n => format!("{n} janelas abertas"),
            };
            let mut v = vec![Row::Head(i.key.clone(), name.clone(), note), Row::Line];
            if i.wins.is_empty() {
                v.push(item('\u{E8A7}', &format!("Abrir {name}"), open(&i.target)));
            } else {
                v.push(item('\u{E710}', "Nova janela", open(&i.target)));
                // Com uma só janela, a lista não acrescentava nada.
                if i.wins.len() > 1 {
                    v.push(Row::Line);
                    for w in i.wins.iter().take(12) {
                        let t: String = platform::title_of(*w).chars().take(38).collect();
                        v.push(item(if *w == self.active { '\u{E73E}' } else { ' ' }, &t, Do::Focus(*w)));
                    }
                }
                let others: Vec<isize> = self.items.iter().filter(|o| o.key != i.key).flat_map(|o| o.wins.clone()).collect();
                let all: Vec<isize> = self.items.iter().flat_map(|o| o.wins.clone()).collect();
                v.push(Row::Line);
                v.push(item('\u{ED1A}', &format!("Ocultar {name}"), Do::Hide(i.wins.clone())));
                if !others.is_empty() {
                    v.push(item('\u{E8C4}', "Ocultar as outras", Do::Hide(others)));
                    v.push(item('\u{E7B3}', "Mostrar todas", Do::Unhide(all)));
                }
            }
            v.push(Row::Line);
            v.push(if i.pinned {
                item('\u{E77A}', "Tirar da dock", Do::Pin(i.key.clone(), false))
            } else {
                item('\u{E718}', "Manter na dock", Do::Pin(i.key.clone(), true))
            });
            if i.target.contains(":\\") && !i.target.to_lowercase().ends_with(".lnk") {
                v.push(item('\u{E838}', "Mostrar na pasta", Do::Reveal(i.target.clone())));
            }
            if !i.wins.is_empty() {
                v.push(Row::Line);
                v.push(item('\u{E711}', &format!("Terminar {name}"), Do::Close(i.wins.clone())));
            }
            v
        };
        let of_trash = |i: &Item| {
            vec![
                Row::Head(i.key.clone(), i.name.clone(), "O que apagaste".into()),
                Row::Line,
                item('\u{E8A7}', "Abrir", open(&i.target)),
                item('\u{E74D}', "Esvaziar…", Do::EmptyTrash),
            ]
        };
        match m {
            Menu::Nimbo => {
                let mut v = vec![
                    Row::Head(MONO.into(), "Nimbo".into(), format!("Versão {}", env!("CARGO_PKG_VERSION"))),
                    Row::Line,
                    key('\u{E721}', "Pesquisar…", self.search_hint, Do::Search),
                    item('\u{E946}', "Acerca deste PC", open("ms-settings:about")),
                    key('\u{E713}', "Definições do sistema…", "Win+I", open("ms-settings:")),
                    item('\u{EC50}', "Explorador do Windows", Do::WindowsExplorer),
                    item('\u{E719}', "Microsoft Store…", open("ms-windows-store:")),
                    key('\u{E9D9}', "Gestor de Tarefas", "Ctrl+Shift+Esc", open("taskmgr.exe")),
                    Row::Line,
                ];
                v.extend(mine());
                v.extend([
                    Row::Line,
                    key('\u{E72E}', "Bloquear o ecrã", "Win+L", Do::Lock),
                    item('\u{E7E8}', "Encerrar, reiniciar ou suspender…", Do::PowerOff),
                ]);
                v
            }
            Menu::Front => match self.front() {
                Some(i) => of_app(i),
                None => vec![
                    item('\u{E710}', "Nova janela de Ficheiros", open(crate::model::FILES)),
                    item('\u{E771}', "Mudar o fundo…", open("ms-settings:personalization-background")),
                ],
            },
            Menu::Window => vec![
                key('\u{E921}', "Minimizar", "Win+↓", Do::Hide(vec![self.active])),
                key('\u{E922}', "Maximizar ou repor", "Win+↑", Do::Maximize(self.active)),
                Row::Line,
                key('\u{E90C}', "Encostar à esquerda", "Win+←", Do::Half(self.active, false)),
                key('\u{E90D}', "Encostar à direita", "Win+→", Do::Half(self.active, true)),
                Row::Line,
                key('\u{E711}', "Fechar janela", "Alt+F4", Do::Close(vec![self.active])),
            ],
            Menu::Tray(Some(n)) => match self.tray.get(n) {
                Some(t) => vec![
                    Row::Head(t.key.clone(), t.name.chars().take(28).collect(), "Em segundo plano".into()),
                    Row::Line,
                    item('\u{E8A7}', "Abrir", open(&t.target)),
                    item('\u{E838}', "Mostrar na pasta", Do::Reveal(t.target.clone())),
                    item('\u{E9D9}', "Gestor de Tarefas", open("taskmgr.exe")),
                ],
                None => vec![],
            },
            Menu::Tray(None) => (self.tray.iter().skip(self.tray_shown()))
                .map(|t| Row::Item(Entry { glyph: '\u{E71D}', text: t.name.chars().take(38).collect(), hint: "", act: open(&t.target), picture: Some(t.key.clone()) }))
                .collect(),
            Menu::Dock(n) => match n.and_then(|n| self.items.get(n)) {
                Some(i) if i.key == crate::model::TRASH => of_trash(i),
                Some(i) => of_app(i),
                None => {
                    let mut v = mine();
                    if self.arranged {
                        v.insert(0, item('\u{E777}', "Repor a dock original", Do::ResetDock));
                    }
                    v
                }
            },
        }
    }
    /// Onde fica cada linha do menu, com origem no canto dele.
    fn menu_places(&self) -> Vec<(Rect, usize)> {
        let mut y = 6.0;
        let w = self.menu.at.w;
        self.menu_rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let h = row.height();
                y += h;
                (rect(6.0, y - h, w - 12.0, h), i)
            })
            .collect()
    }

    /// Abre um menu com o canto em `x` (ou centrado, por cima da dock).
    pub fn open_menu(&mut self, m: Menu, x: f32) -> Result<()> {
        if self.menu_open.is_some_and(|o| o.0 == m) {
            return self.close_all();
        }
        self.open_panel(false)?;
        self.open_month(false)?;
        self.close_search()?;
        self.hide_pods()?;
        self.show_label(None)?;
        let was = self.menu_open.replace((m, x)).is_some();
        self.menu_hot = None;
        self.menu_rows = self.rows(m);
        let sh = &self.gfx.shared;
        let wide = |t: &str, size, weight| sh.measure(t, size, weight, None).0;
        let widest = self.menu_rows.iter().map(|r| match r {
            Row::Line => 0.0,
            Row::Head(_, name, note) => 44.0 + wide(name, 13.5, 600).max(wide(note, 11.0, 400)),
            Row::Item(e) => 34.0 + wide(&e.text, 13.0, 400) + if e.hint.is_empty() { 0.0 } else { 28.0 + wide(e.hint, 11.5, 400) },
        });
        let w = (widest.fold(0.0, f32::max).ceil() + 32.0).max(230.0);
        let h = 12.0 + self.menu_rows.iter().map(Row::height).sum::<f32>();
        let dock = matches!(m, Menu::Dock(_));
        let left = if dock { x - w / 2.0 } else { x };
        let y = if dock { self.dock.at.y - h - 12.0 } else { TOP + 3.0 };
        self.menu.at = rect(left.clamp(6.0, (self.size.0 - w - 6.0).max(6.0)), y, w, h);
        let r = self.px(self.menu.at);
        self.menu.glass.pin(&self.menu.holder, r.w, r.h)?;
        self.menu.glass.move_to(Shape { rect: r, radius: 14.0 * self.k }, None)?;
        self.paint_menu()?;
        if was {
            self.menu.glass.show()?;
        } else {
            self.menu.glass.pop_in((x * self.k, if dock { r.bottom() } else { r.y }), self.motion.content_out())?;
        }
        self.refresh_top()
    }

    fn paint_menu(&mut self) -> Result<()> {
        let (p, hot, at) = (self.colors, self.menu_hot, self.menu.at);
        let places = self.menu_places();
        // Branco sobre a cor de destaque, como no Mac: escurece-a até se ler bem.
        let mut lit = p.accent;
        while lit.contrast(Color::WHITE) < 4.5 {
            lit = lit.mix(Color::BLACK, 0.06);
        }
        self.menu.layer.paint(at.w, at.h, self.k, |d| {
            for (r, i) in &places {
                match &self.menu_rows[*i] {
                    Row::Line => d.fill(rect(r.x + 10.0, r.cy() - 0.5, r.w - 20.0, 1.0), 0.0, p.text.alpha(0.13)),
                    Row::Head(key, name, note) => {
                        let a = rect(r.x + 8.0, r.y + 7.0, 32.0, 32.0);
                        match self.pictures.get(key) {
                            Some(b) => d.image_fit(b, a, 1.0),
                            None => d.fill(a, 9.0, p.raised),
                        }
                        let w = r.w - 60.0;
                        d.text(name, rect(r.x + 50.0, r.y + 6.0, w, 18.0), text(13.5, 600, Align::Left, p.text));
                        d.text(note, rect(r.x + 50.0, r.y + 24.0, w, 15.0), text(11.0, 400, Align::Left, p.dim));
                    }
                    Row::Item(e) => {
                        let on = hot == Some(*i);
                        if on {
                            d.fill(*r, 8.0, lit);
                        }
                        let (main, soft) = if on { (Color::WHITE, Color::WHITE.alpha(0.85)) } else { (p.text, p.dim) };
                        match e.picture.as_ref().and_then(|k| self.pictures.get(k)) {
                            Some(b) => d.image_fit(b, rect(r.x + 8.0, r.y + 5.0, 18.0, 18.0), 1.0),
                            None => d.icon(e.glyph, rect(r.x + 6.0, r.y, 22.0, r.h), 13.0, soft),
                        }
                        d.text(&e.text, rect(r.x + 34.0, r.y, r.w - 44.0, r.h), text(13.0, 400, Align::Left, main));
                        d.text(e.hint, rect(r.x + 34.0, r.y, r.w - 46.0, r.h), text(11.5, 400, Align::Right, soft));
                    }
                }
            }
        })
    }

    // ---- Dock ----

    fn paint_apps(&mut self) -> Result<()> {
        let (r, p, k, m) = (self.dock.at, self.colors, self.k, self.motion);
        let (cell, art) = (self.cell(), self.art());

        let mut all: Vec<(String, String, f32, Dot)> = vec![(START.into(), "N".into(), self.icon_x(0), Dot::None)];
        for (n, i) in self.items.iter().enumerate() {
            let dot = if i.wins.iter().any(|w| self.wants.contains(w)) {
                Dot::Wants
            } else if i.wins.contains(&self.active) {
                Dot::Active
            } else if i.wins.is_empty() {
                Dot::None
            } else {
                Dot::Open
            };
            all.push((i.key.clone(), i.name.clone(), self.icon_x(self.slot(n) + 1), dot));
        }
        let held = self.drag.as_ref().filter(|d| d.moving).map(|d| d.key.clone());
        let shelf = self.shelf.Children()?;
        let gone: Vec<String> = self.icons.keys().filter(|x| !all.iter().any(|y| y.0 == **x)).cloned().collect();
        for g in gone {
            if let Some(i) = self.icons.remove(&g) {
                shelf.Remove(&i.outer)?;
            }
        }
        // Os ícones sobem um pouco para dar lugar ao ponto.
        let top = (r.h - art) / 2.0 - 2.0;
        for (key, name, x, dot) in all {
            let fresh = !self.icons.contains_key(&key);
            if fresh {
                let i = self.new_icon(&key, &name)?;
                shelf.InsertAtTop(&i.outer)?;
                fade(&i.outer, Some(0.0), 1.0, m.content_in(), Duration::ZERO)?;
                self.icons.insert(key.clone(), i);
            }
            let Some(i) = self.icons.get_mut(&key) else { continue };
            if held.as_ref() != Some(&key) {
                glide(&i.outer, (x * k).round(), (top * k).round(), m.follow().filter(|_| !fresh))?;
            }
            if i.dot_state != Some(dot) {
                i.dot_state = Some(dot);
                i.dot.paint(cell, 5.0, k, |d| {
                    let (w, col) = match dot {
                        Dot::None => return,
                        Dot::Open => (4.0, p.dim),
                        Dot::Active => (14.0, p.accent),
                        Dot::Wants => (14.0, p.warn),
                    };
                    let r = rect((cell - w) / 2.0, 0.5, w, 4.0);
                    // Uma auréola escura, para se ver em qualquer papel de parede.
                    d.fill(r.inset(-0.5, -0.5), 2.5, Color::BLACK.alpha(0.35));
                    d.fill(r, 2.0, col);
                })?;
            }
        }
        Ok(())
    }

    // ---- Arrumar a dock ----

    /// Onde fica o ícone `n` enquanto outro anda no ar.
    fn slot(&self, n: usize) -> usize {
        let Some(d) = self.drag.as_ref().filter(|d| d.moving) else { return n };
        let Some(from) = self.items.iter().position(|i| i.key == d.key) else { return n };
        if n == from {
            return d.to;
        }
        let n = if n > from { n - 1 } else { n };
        n + (!d.out && n >= d.to) as usize
    }
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    /// Devolve se tratou do movimento: enquanto se arrasta, não há mais nada.
    fn drag_to(&mut self, x: f32, y: f32) -> Result<bool> {
        let Some(mut g) = self.drag.take() else { return Ok(false) };
        if !g.moving && (x - g.from.0).hypot(y - g.from.1) < 7.0 {
            self.drag = Some(g);
            return Ok(false);
        }
        let first = !std::mem::replace(&mut g.moving, true);
        let d = self.dock.at;
        let last = self.items.iter().filter(|i| i.key != TRASH).count().saturating_sub(1);
        let to = (((x - d.x - PAD) / self.cell()).floor().max(1.0) as usize - 1).min(last);
        let out = y < d.y - 40.0;
        let changed = first || (to, out) != (g.to, g.out);
        (g.to, g.out) = (to, out);
        let (cell, art, k) = (self.cell(), self.art(), self.k);
        if let Some(i) = self.icons.get(&g.key) {
            if first {
                // Por cima dos outros.
                let kids = self.shelf.Children()?;
                kids.Remove(&i.outer)?;
                kids.InsertAtTop(&i.outer)?;
            }
            if changed {
                i.outer.SetOpacity(if out { 0.55 } else { 1.0 })?;
            }
            glide(&i.outer, ((x - d.x - cell / 2.0) * k).round(), ((y - d.y - art / 2.0) * k).round(), None)?;
        }
        self.drag = Some(g);
        if first {
            self.pressed = None;
            self.show_label(None)?;
            self.widen(None)?;
        }
        if changed {
            self.paint_apps()?;
        }
        Ok(true)
    }
    /// Largou: a app e o sítio novo, ou `None` se foi para fora.
    pub fn drop_icon(&mut self) -> Result<Option<(String, Option<usize>)>> {
        let Some(g) = self.drag.take().filter(|g| g.moving) else { return Ok(None) };
        if let Some(i) = self.icons.get(&g.key) {
            i.outer.SetOpacity(1.0)?;
        }
        self.paint_apps()?;
        Ok(Some((g.key, (!g.out).then_some(g.to))))
    }

    fn new_icon(&self, key: &str, name: &str) -> Result<Icon> {
        let c = &self.gfx.compositor;
        let (k, cell, art) = (self.k, self.cell() * self.k, self.art() * self.k);
        let outer = c.CreateContainerVisual()?;
        outer.SetSize(v2(cell, self.cfg.dock_height * k))?;
        let grow = c.CreateContainerVisual()?;
        let inner = c.CreateContainerVisual()?;
        for v in [&grow, &inner] {
            v.SetSize(v2(cell, art))?;
            // Cresce e salta a partir da base.
            v.SetCenterPoint(v3(cell / 2.0, art))?;
        }
        let i = Icon { outer, inner, art: self.gfx.layer()?, dot: self.gfx.layer()?, dot_state: None };
        i.inner.Children()?.InsertAtTop(&i.art.visual)?;
        grow.Children()?.InsertAtTop(&i.inner)?;
        i.outer.Children()?.InsertAtTop(&i.dot.visual)?;
        i.outer.Children()?.InsertAtTop(&grow)?;

        // A ampliação do macOS, calculada pelo próprio compositor (ver `spread`):
        // `d` é a distância ao rato, `l.k` vai de 0 a 1 quando ele entra na dock.
        let (r, m) = (self.reach() * k, self.cfg.hover_zoom - 1.0);
        let d = format!("Clamp(o.Offset.X + {} - l.x, -{r}, {r})", cell / 2.0);
        let run = |v: &Visual, name: &HSTRING, e: String| -> Result<()> {
            let e = c.CreateExpressionAnimationWithExpression(&HSTRING::from(e))?;
            e.SetReferenceParameter(h!("l"), &self.lens.props)?;
            e.SetReferenceParameter(h!("o"), &i.outer)?;
            v.StartAnimation(name, &e)
        };
        let shift = format!("l.k * {m} * ({d} / 2 + {} * Sin({PI} * {d} / {r}))", r / TAU);
        let size = format!("(1 + l.k * {m} * (0.5 + 0.5 * Cos({PI} * {d} / {r})))");
        let grow: Visual = grow.cast()?;
        run(&grow, h!("Offset"), format!("Vector3({shift}, 0, 0)"))?;
        run(&grow, h!("Scale"), format!("Vector3({size}, {size}, 1)"))?;
        let low = ((self.cfg.dock_height + self.art()) / 2.0 - 5.5) * k;
        run(&i.dot.visual.cast()?, h!("Offset"), format!("Vector3({shift}, {}, 0)", low.round()))?;

        self.paint_icon(&i, self.pictures.get(key).map(|b| &**b), name)?;
        Ok(i)
    }

    fn paint_icon(&self, i: &Icon, picture: Option<&Bitmap>, name: &str) -> Result<()> {
        let (art, p) = (self.art(), self.colors);
        // Pintado já do tamanho máximo, para continuar nítido quando cresce.
        i.art.paint(art, art, self.k * self.cfg.hover_zoom, |d: &mut Painter| match picture {
            Some(b) => d.image_fit(b, d.area(), 1.0),
            None => {
                let a = d.area().inset(2.0, 2.0);
                d.fill(a, a.w * 0.26, p.raised);
                let first: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
                d.text(&first, a, text(art * 0.46, 600, Align::Center, p.text));
            }
        })?;
        i.art.stretch()?;
        let side = (art * self.k).round();
        i.art.visual.SetSize(v2(side, side))?;
        i.art.visual.SetOffset(v3(((self.cell() * self.k - side) / 2.0).round(), 0.0))
    }

    // ---- Control Center ----

    pub fn panel_open(&self) -> bool {
        self.panel.glass.visible()
    }
    pub fn open_panel(&mut self, on: bool) -> Result<()> {
        if on == self.panel_open() {
            return Ok(());
        }
        let time = self.motion.popover();
        if on {
            self.close_menu()?;
            self.close_search()?;
            self.open_month(false)?;
            self.hide_pods()?;
            self.paint_panel_at(None)?;
            let r = self.px(self.panel.at);
            self.panel.glass.pop_in((r.right() - 90.0 * self.k, r.y), time)?;
        } else {
            self.sliding = None;
            self.panel.glass.pop_out(time)?;
        }
        self.refresh_top()
    }

    /// As peças do painel, com origem no canto dele. O último ponto é a altura.
    fn panel_parts(&self) -> Vec<(Rect, Action)> {
        let (w, q) = (PANEL, &self.quick);
        let half = (w - 36.0) / 2.0;
        let mut v = vec![];
        let mut y = 12.0;
        v.push((rect(12.0, y, half, 60.0), if q.wifi.is_some() { Action::Order(Order::Wifi) } else { Action::Open("ms-settings:network") }));
        v.push((rect(24.0 + half, y, half, 60.0), if q.bluetooth.is_some() { Action::Order(Order::Bluetooth) } else { Action::Open("ms-settings:bluetooth") }));
        y += 72.0;
        // O altifalante no canto do cartão corta e repõe o som.
        v.push((rect(w - 48.0, y, 36.0, 25.0), Action::Order(Order::Mute)));
        v.push((rect(12.0, y, w - 24.0, 58.0), Action::Slide(Slider::Volume)));
        y += 70.0;
        // Uma só saída não dá que escolher.
        if q.outputs.len() > 1 {
            y += 28.0;
            for n in 0..q.outputs.len().min(6) {
                v.push((rect(12.0, y, w - 24.0, 32.0), Action::Order(Order::Output(n))));
                y += 32.0;
            }
            y += 16.0;
        }
        if q.brightness.is_some() {
            v.push((rect(12.0, y, w - 24.0, 58.0), Action::Slide(Slider::Brightness)));
            y += 70.0;
        }
        if self.song.is_some() {
            for (n, key) in [PlayerKey::Previous, PlayerKey::Toggle, PlayerKey::Next].into_iter().enumerate() {
                v.push((rect(w - 12.0 - 106.0 + 34.0 * n as f32, y, 34.0, 60.0), Action::Music(key)));
            }
            y += 72.0;
        }
        let four = (w - 24.0 - 36.0) / 4.0;
        for (n, a) in [Action::Open("ms-screenclip:"), Action::Open("ms-settings:display"), Action::Open("ms-settings:"), Action::Lock].into_iter().enumerate() {
            v.push((rect(12.0 + (four + 12.0) * n as f32, y, four, 58.0), a));
        }
        v
    }

    fn paint_panel(&mut self) -> Result<()> {
        if self.panel_open() {
            self.paint_panel_at(self.motion.panel())
        } else {
            Ok(())
        }
    }
    fn paint_panel_at(&mut self, spring: Option<smooth_motion::Spring>) -> Result<()> {
        let (p, q, song) = (self.colors, self.quick.clone(), self.song.clone());
        let parts = self.panel_parts();
        let h = parts.iter().map(|s| s.0.bottom()).fold(0.0, f32::max) + 12.0;
        self.panel.at = rect(self.size.0 - PANEL - 8.0, TOP + 8.0, PANEL, h);
        let r = self.px(self.panel.at);
        self.panel.glass.pin(&self.panel.holder, r.w, r.h)?;
        self.panel.glass.move_to(Shape { rect: r, radius: 24.0 * self.k }, spring)?;
        self.panel.layer.paint(PANEL, h, self.k, |d| {
            let tile = |d: &Painter, r: Rect, glyph: char, name: &str, sub: &str, on: bool| {
                d.fill(r, 18.0, p.card);
                d.circle(r.x + 27.0, r.cy(), 16.0, if on { p.accent } else { p.track });
                d.icon(glyph, rect(r.x + 11.0, r.y, 32.0, r.h), 14.0, if on { p.on_accent } else { p.text });
                d.text(name, rect(r.x + 51.0, r.cy() - 16.0, r.w - 57.0, 16.0), text(12.5, 600, Align::Left, p.text));
                d.text(sub, rect(r.x + 51.0, r.cy() + 1.0, r.w - 57.0, 14.0), text(11.0, 400, Align::Left, p.dim));
            };
            let state = |on: bool| if on { "Ligado" } else { "Desligado" };
            let (mut music, mut mute) = (None, None);
            for (r, a) in &parts {
                match a {
                    Action::Order(Order::Wifi) => {
                        let on = q.wifi == Some(true);
                        tile(d, *r, '\u{E701}', "Wi-Fi", if on && !q.network.is_empty() { &q.network } else { state(on) }, on);
                    }
                    Action::Open("ms-settings:network") => {
                        let on = !q.network.is_empty();
                        tile(d, *r, '\u{E839}', "Rede", if on { &q.network } else { "Sem ligação" }, on);
                    }
                    Action::Order(Order::Mute) => mute = Some(*r),
                    Action::Order(Order::Output(n)) => {
                        let count = q.outputs.len().min(6) as f32;
                        if *n == 0 {
                            d.fill(rect(r.x, r.y - 28.0, r.w, 28.0 + 32.0 * count + 4.0), 18.0, p.card);
                            d.text("Ouvir em", rect(r.x + 14.0, r.y - 22.0, 160.0, 16.0), text(12.0, 600, Align::Left, p.text));
                        }
                        let (name, on) = &q.outputs[*n];
                        d.circle(r.x + 26.0, r.cy(), 12.0, if *on { p.accent } else { p.track });
                        d.icon(output_glyph(name), rect(r.x + 14.0, r.y, 24.0, r.h), 11.5, if *on { p.on_accent } else { p.text });
                        d.text(name, rect(r.x + 48.0, r.y, r.w - 62.0, r.h), text(12.5, if *on { 600 } else { 400 }, Align::Left, p.text));
                    }
                    Action::Order(Order::Bluetooth) => tile(d, *r, '\u{E702}', "Bluetooth", state(q.bluetooth == Some(true)), q.bluetooth == Some(true)),
                    Action::Open("ms-settings:bluetooth") => tile(d, *r, '\u{E702}', "Bluetooth", "Não disponível", false),
                    Action::Slide(s) => {
                        let (name, glyph, v) = match s {
                            Slider::Volume => ("Som", self.volume_glyph(), if q.muted { 0.0 } else { q.volume }),
                            Slider::Brightness => ("Ecrã", '\u{E706}', q.brightness.unwrap_or(0.0)),
                        };
                        d.fill(*r, 18.0, p.card);
                        d.text(name, rect(r.x + 14.0, r.y + 6.0, 120.0, 16.0), text(12.0, 600, Align::Left, p.text));
                        let t = track(*r);
                        d.fill(t, t.h / 2.0, p.track);
                        // Nunca mais curto do que o botão redondo.
                        let w = t.h + (t.w - t.h) * v.clamp(0.0, 1.0);
                        d.fill(rect(t.x, t.y, w, t.h), t.h / 2.0, Color::WHITE.alpha(0.92));
                        d.icon(glyph, rect(t.x, t.y, t.h, t.h), 12.0, rgb(0x2a2a30));
                    }
                    Action::Music(key) => {
                        let all = music.get_or_insert(*r);
                        if *key == PlayerKey::Previous {
                            let card = rect(12.0, r.y, PANEL - 24.0, r.h);
                            d.fill(card, 18.0, p.card);
                            if let Some(s) = &song {
                                let w = all.x - 32.0;
                                d.text(&s.title, rect(26.0, card.cy() - 16.0, w, 16.0), text(12.5, 600, Align::Left, p.text));
                                d.text(&s.artist, rect(26.0, card.cy() + 1.0, w, 14.0), text(11.0, 400, Align::Left, p.dim));
                            }
                        }
                        let playing = song.as_ref().is_some_and(|s| s.playing);
                        let g = match key {
                            PlayerKey::Previous => '\u{E892}',
                            PlayerKey::Toggle if playing => '\u{E769}',
                            PlayerKey::Toggle => '\u{E768}',
                            PlayerKey::Next => '\u{E893}',
                        };
                        d.icon(g, *r, 16.0, p.text);
                    }
                    Action::Open(_) | Action::Lock => {
                        let (g, t) = match a {
                            Action::Open("ms-screenclip:") => ('\u{E722}', "Captura"),
                            Action::Open("ms-settings:display") => ('\u{E7F4}', "Ecrã"),
                            Action::Lock => ('\u{E72E}', "Bloquear"),
                            _ => ('\u{E713}', "Definições"),
                        };
                        d.fill(*r, 18.0, p.card);
                        d.icon(g, rect(r.x, r.y + 6.0, r.w, 28.0), 16.0, p.text);
                        d.text(t, rect(r.x, r.y + 35.0, r.w, 14.0), text(10.0, 500, Align::Center, p.dim));
                    }
                    _ => {}
                }
            }
            // Só no fim, para ficar por cima do cartão.
            if let Some(r) = mute {
                d.icon(if q.muted { '\u{E74F}' } else { '\u{E767}' }, r, 13.0, if q.muted { p.warn } else { p.dim });
            }
        })
    }

    // ---- AirPods ----

    pub fn show_pods(&mut self, n: Pods) -> Result<()> {
        self.close_all()?;
        let p = self.colors;
        let cells: Vec<_> = [("Esquerdo", n.left), ("Direito", n.right), ("Caixa", n.case)].into_iter().filter_map(|(t, c)| Some((t, c?))).collect();
        let (w, h) = (300.0, if cells.is_empty() { 72.0 } else { 164.0 });
        self.pods.at = rect(self.size.0 - w - 8.0, TOP + 8.0, w, h);
        let r = self.px(self.pods.at);
        self.pods.glass.pin(&self.pods.holder, r.w, r.h)?;
        self.pods.glass.move_to(Shape { rect: r, radius: 26.0 * self.k }, None)?;
        self.pods.layer.paint(w, h, self.k, |d| {
            d.circle(38.0, 36.0, 20.0, p.accent);
            d.icon('\u{E7F6}', rect(18.0, 16.0, 40.0, 40.0), 18.0, p.on_accent);
            d.text(&n.name, rect(70.0, 18.0, w - 84.0, 18.0), text(14.0, 600, Align::Left, p.text));
            d.text("Ligados", rect(70.0, 38.0, w - 84.0, 15.0), text(11.5, 400, Align::Left, p.dim));
            let each = w / cells.len().max(1) as f32;
            for (i, (name, c)) in cells.iter().enumerate() {
                let x = each * (i as f32 + 0.5);
                let col = if c.level <= 0.2 && !c.charging { p.bad } else { p.good };
                d.ring(x, 100.0, 22.0, 4.0, c.level, col, p.track);
                d.text(&format!("{:.0}%", c.level * 100.0), rect(x - 22.0, 90.0, 44.0, 20.0), text(12.0, 600, Align::Center, p.text));
                if c.charging {
                    d.icon('\u{E945}', rect(x + 14.0, 74.0, 14.0, 14.0), 11.0, p.good);
                }
                d.text(name, rect(x - 40.0, 130.0, 80.0, 16.0), text(11.0, 500, Align::Center, p.dim));
            }
        })?;
        self.pods.glass.pop_in((r.right(), r.y), self.motion.popover())?;
        self.pods_news = Some((n, Instant::now() + Duration::from_secs(7)));
        Ok(())
    }
    fn hide_pods(&mut self) -> Result<()> {
        if self.pods_news.take().is_some() {
            self.pods.glass.pop_out(self.motion.popover())?;
        }
        Ok(())
    }

    // ---- Pesquisa ----

    pub fn search_open(&self) -> bool {
        self.search.glass.visible()
    }
    fn close_search(&mut self) -> Result<()> {
        if self.search_open() {
            self.search.glass.pop_out(self.motion.content_out())?;
            self.search_spots.clear();
            // Os ícones só serviam para os resultados.
            self.pictures.retain(|k, _| !k.starts_with("s:"));
        }
        Ok(())
    }
    pub fn show_search(&mut self, f: &Find) -> Result<()> {
        let fresh = !self.search_open();
        let (p, k) = (self.colors, self.k);
        let h = FIELD + if f.hits.is_empty() { 0.0 } else { 9.0 + HIT * f.hits.len() as f32 + 6.0 };
        let w = FIND.min(self.size.0 - 24.0);
        // O topo não se mexe: a caixa só cresce para baixo.
        self.search.at = rect(((self.size.0 - w) / 2.0).round(), (self.size.1 * 0.2).round(), w, h);
        self.search_spots = (0..f.hits.len()).map(|n| (rect(6.0, FIELD + 9.0 + HIT * n as f32, w - 12.0, HIT), n)).collect();
        let r = self.px(self.search.at);
        self.search.glass.pin(&self.search.holder, r.w, r.h)?;
        self.search.glass.move_to(Shape { rect: r, radius: 20.0 * k }, self.motion.panel().filter(|_| !fresh))?;
        let mut lit = p.accent;
        while lit.contrast(Color::WHITE) < 4.5 {
            lit = lit.mix(Color::BLACK, 0.06);
        }
        self.search.layer.paint(w, h, k, |d| {
            d.icon('\u{E721}', rect(12.0, 0.0, 40.0, FIELD), 19.0, p.dim);
            let inner = rect(58.0, 0.0, w - 80.0, FIELD);
            let size = 21.0;
            let long = |n: usize| d.shared().measure(&f.field.part(0, n), size, 400, None).0;
            let skip = (long(f.field.caret) - inner.w + 6.0).max(0.0);
            let (a, b) = f.field.range();
            let (xa, xb, xc) = (inner.x - skip + long(a), inner.x - skip + long(b), inner.x - skip + long(f.field.caret));
            d.clip(inner);
            if f.field.is_empty() {
                d.text("Apps, ficheiros, definições ou contas", inner.offset(4.0, 0.0), text(size, 400, Align::Left, p.dim.alpha(0.6)));
            }
            if a != b {
                d.fill(rect(xa, inner.cy() - 14.0, xb - xa, 28.0), 4.0, p.accent.alpha(0.45));
            }
            d.text(&f.field.text(), rect(inner.x - skip, 0.0, 20000.0, FIELD), text(size, 400, Align::Left, p.text));
            d.fill(rect(xc, inner.cy() - 13.0, 2.0, 26.0), 1.0, p.accent);
            d.unclip();
            if !f.hits.is_empty() {
                d.fill(rect(14.0, FIELD, w - 28.0, 1.0), 0.0, p.text.alpha(0.13));
            }
            for ((r, n), hit) in self.search_spots.iter().zip(&f.hits) {
                let on = *n == f.pick;
                if on {
                    d.fill(*r, 12.0, lit);
                }
                let (main, soft) = if on { (Color::WHITE, Color::WHITE.alpha(0.8)) } else { (p.text, p.dim) };
                match self.pictures.get(&hit.icon.0) {
                    Some(b) => d.image_fit(b, rect(r.x + 12.0, r.y + 8.0, 30.0, 30.0), 1.0),
                    None => d.icon(hit.glyph, rect(r.x + 12.0, r.y, 30.0, r.h), 18.0, soft),
                }
                let t = rect(r.x + 54.0, r.y + 5.0, r.w - 70.0, 20.0);
                d.text(&hit.name, t, text(14.5, 500, Align::Left, main));
                d.text(&hit.note, rect(t.x, r.y + 25.0, t.w, 15.0), text(11.0, 400, Align::Left, soft));
            }
        })?;
        if fresh {
            self.search.glass.pop_in((r.cx(), r.y), self.motion.popover())?;
        }
        self.find_spots()
    }

    // ---- Calendário ----

    pub fn month_open(&self) -> bool {
        self.month.glass.visible()
    }
    pub fn open_month(&mut self, on: bool) -> Result<()> {
        if on == self.month_open() {
            return Ok(());
        }
        let time = self.motion.popover();
        if on {
            self.close_menu()?;
            self.close_search()?;
            self.open_panel(false)?;
            self.hide_pods()?;
            let (y, m, _) = platform::today();
            self.month_at = (y, m);
            self.paint_month()?;
            let r = self.px(self.month.at);
            self.month.glass.pop_in((r.right() - 60.0 * self.k, r.y), time)?;
        } else {
            self.month.glass.pop_out(time)?;
        }
        self.refresh_top()
    }
    pub fn turn(&mut self, by: i32) -> Result<()> {
        let (y, m, _) = platform::today();
        self.month_at = if by == 0 { (y, m) } else { dates::shift(self.month_at.0, self.month_at.1, by) };
        self.paint_month()
    }
    /// Onde começam os dias: por cima ficam o mês e as letras da semana.
    const DAYS_AT: f32 = 74.0;
    fn month_parts(&self) -> Vec<(Rect, Action)> {
        let h = self.month.at.h;
        vec![
            (rect(12.0, 10.0, MONTH - 96.0, 32.0), Action::Turn(0)),
            (rect(MONTH - 80.0, 10.0, 34.0, 32.0), Action::Turn(-1)),
            (rect(MONTH - 46.0, 10.0, 34.0, 32.0), Action::Turn(1)),
            (rect(12.0, h - 46.0, MONTH - 24.0, 34.0), Action::Open("ms-actioncenter:")),
        ]
    }
    fn paint_month(&mut self) -> Result<()> {
        let (p, (year, month), today, weather) = (self.colors, self.month_at, platform::today(), self.weather.clone());
        let city = self.cfg.weather.clone();
        let days = Self::DAYS_AT + 6.0 * 32.0;
        let h = days + if weather.is_some() { 64.0 } else { 0.0 } + 8.0 + 46.0;
        self.month.at = rect(self.size.0 - MONTH - 8.0, TOP + 8.0, MONTH, h);
        let r = self.px(self.month.at);
        self.month.glass.pin(&self.month.holder, r.w, r.h)?;
        self.month.glass.move_to(Shape { rect: r, radius: 22.0 * self.k }, None)?;
        let parts = self.month_parts();
        self.month.layer.paint(MONTH, h, self.k, |d| {
            let title = format!("{} {year}", dates::MONTHS[month as usize - 1]);
            d.text(&title, rect(20.0, 10.0, MONTH - 110.0, 32.0), text(15.0, 700, Align::Left, p.text));
            d.icon('\u{E76B}', parts[1].0, 11.0, p.text);
            d.icon('\u{E76C}', parts[2].0, 11.0, p.text);
            let x = |i: usize| (MONTH - DAY * 7.0) / 2.0 + DAY * (i % 7) as f32;
            for (i, l) in dates::DAYS.iter().enumerate() {
                d.text(l, rect(x(i), 50.0, DAY, 18.0), text(11.0, 600, Align::Center, p.dim));
            }
            for (i, (n, mine)) in dates::grid(year, month).into_iter().enumerate() {
                let r = rect(x(i), Self::DAYS_AT + 32.0 * (i / 7) as f32, DAY, 32.0);
                let now = mine && (year, month, n) == today;
                if now {
                    d.circle(r.cx(), r.cy(), 14.5, p.accent);
                }
                let col = match (now, mine, i % 7 >= 5) {
                    (true, ..) => p.on_accent,
                    (_, false, _) => p.dim.alpha(0.35),
                    (_, _, true) => p.dim,
                    _ => p.text,
                };
                d.text(&n.to_string(), r, text(13.0, if now { 700 } else { 500 }, Align::Center, col));
            }
            if let Some(t) = &weather {
                let c = rect(12.0, days + 6.0, MONTH - 24.0, 52.0);
                d.fill(c, 14.0, p.card);
                d.text(t.symbol, rect(c.x + 10.0, c.y, 34.0, c.h), text(22.0, 400, Align::Center, p.text));
                d.text(&format!("{}°  {}", t.degrees, t.words), rect(c.x + 54.0, c.y + 8.0, c.w - 64.0, 19.0), text(13.5, 600, Align::Left, p.text));
                d.text(&format!("{city}, dados do Open-Meteo"), rect(c.x + 54.0, c.y + 28.0, c.w - 64.0, 15.0), text(11.0, 400, Align::Left, p.dim));
            }
            let b = parts[3].0;
            d.fill(b, 12.0, p.card);
            d.text("Notificações do Windows", b, text(12.5, 500, Align::Center, p.text));
        })
    }
    pub fn set_weather(&mut self, w: Weather) -> Result<()> {
        self.weather = Some(w);
        if self.month_open() {
            self.paint_month()?;
        }
        self.refresh_top()
    }

    // ---- Novidades ----

    /// Devolve se a forma da dock mudou.
    pub fn set_items(&mut self, items: Vec<Item>) -> Result<bool> {
        let moved = items.len() != self.items.len() || !items.iter().zip(&self.items).all(|(a, b)| a.key == b.key);
        if !moved && items == self.items {
            return Ok(false);
        }
        self.items = items;
        if moved {
            self.layout()?;
        } else {
            self.paint_apps()?;
            self.refresh_top()?;
        }
        Ok(moved)
    }
    pub fn item(&self, n: usize) -> Option<&Item> {
        self.items.get(n)
    }
    pub fn picture(img: IconImage) -> Rc<Bitmap> {
        Bitmap::new(img.width as u32, img.height as u32, img.bgra)
    }
    pub fn set_tray(&mut self, t: Vec<Tray>) -> Result<()> {
        self.tray = t;
        self.refresh_top()
    }
    pub fn tray(&self, n: usize) -> Option<&Tray> {
        self.tray.get(n)
    }
    pub fn set_news(&mut self, v: String) -> Result<()> {
        self.news = Some(v);
        self.paint_top()
    }
    pub fn set_picture(&mut self, key: &str, b: Rc<Bitmap>) -> Result<()> {
        if let Some(i) = self.icons.get(key) {
            self.paint_icon(i, Some(&b), "")?;
            fade(&i.art.visual, Some(0.0), 1.0, self.motion.content_in(), Duration::ZERO)?;
        }
        self.pictures.insert(key.into(), b);
        if key.starts_with("t:") {
            self.paint_top()?;
        }
        Ok(())
    }
    pub fn set_active(&mut self, h: isize) -> Result<()> {
        if self.active == h {
            return Ok(());
        }
        self.active = h;
        self.wants.retain(|w| *w != h);
        self.paint_apps()?;
        self.refresh_top()
    }
    pub fn set_wants(&mut self, h: isize) -> Result<()> {
        if h == self.active || self.wants.contains(&h) {
            return Ok(());
        }
        self.wants.push(h);
        self.paint_apps()
    }
    pub fn set_song(&mut self, s: Option<Song>) -> Result<()> {
        self.song = s;
        self.paint_panel()?;
        self.refresh_top()
    }
    pub fn set_time(&mut self, t: (String, String)) -> Result<()> {
        if self.time == t {
            return Ok(());
        }
        self.time = t;
        if self.month_open() {
            self.paint_month()?; // pode ter mudado o dia
        }
        self.refresh_top()
    }
    pub fn set_load(&mut self, l: (f32, f32)) -> Result<()> {
        let q = |l: (f32, f32)| ((l.0 * 100.0).round(), (l.1 * 100.0).round());
        if q(l) == q(self.load) {
            return Ok(());
        }
        self.load = l;
        let parts = self.top_parts();
        self.paint_meters(&parts)
    }
    pub fn set_quick(&mut self, mut s: State) -> Result<()> {
        // Enquanto se arrasta, quem manda é o rato.
        match self.sliding {
            Some((Slider::Volume, _)) => (s.volume, s.muted) = (self.quick.volume, false),
            Some((Slider::Brightness, _)) => s.brightness = self.quick.brightness,
            None => {}
        }
        self.quick = s;
        self.paint_panel()?;
        self.refresh_top()
    }

    // ---- Rato ----

    fn spot(&self, x: f32, y: f32) -> Option<(Rect, Action)> {
        let (x, y) = (x / self.k, y / self.k);
        self.spots.iter().find(|(r, _)| r.contains(x, y)).cloned()
    }
    /// Margem esquerda do que está debaixo do rato: é lá que o menu se alinha.
    pub fn left_of(&self, x: f32, y: f32) -> f32 {
        self.spot(x, y).map_or(x / self.k, |s| s.0.x)
    }
    pub fn action_at(&self, x: f32, y: f32) -> Option<Action> {
        self.spot(x, y).map(|s| s.1)
    }

    /// A dock alarga para dar lugar aos ícones ampliados. Devolve se é preciso
    /// refazer a zona do rato.
    fn widen(&mut self, x: Option<f32>) -> Result<bool> {
        let mut r = self.dock.at;
        if let Some(x) = x {
            let (left, right) = (self.spread(r.x + PAD - x), self.spread(r.right() - PAD - x));
            r = rect(r.x + left, r.y, r.w - left + right, r.h);
            self.lens.follow((x - self.dock.at.x) * self.k)?;
        }
        let on = x.is_some();
        self.dock.glass.move_to(Shape { rect: self.px(r), radius: r.h * 0.36 * self.k }, self.motion.feedback())?;
        if std::mem::replace(&mut self.wide, on) == on {
            return Ok(false);
        }
        self.lens.strength(on as u8 as f32, self.motion.content_in())?;
        Ok(true)
    }

    pub fn hover(&mut self, x: f32, y: f32) -> Result<bool> {
        if self.drag.is_some() {
            let was = self.wide;
            if self.drag_to(x / self.k, y / self.k)? {
                return Ok(was != self.wide);
            }
        }
        if let Some((s, r)) = self.sliding {
            self.slide(s, r, x);
            self.paint_panel()?;
            return Ok(false);
        }
        let (lx, ly) = (x / self.k, y / self.k);
        if let Some((now, _)) = self.menu_open {
            // Com um menu aberto, passar por outro título troca de menu.
            if let Some((r, Action::Menu(m))) = self.spot(x, y) {
                if m != now && !matches!(now, Menu::Dock(_)) {
                    self.open_menu(m, r.x)?;
                }
            }
            let at = self.menu.at;
            let hot = self.menu_places().into_iter().find(|(r, i)| matches!(self.menu_rows[*i], Row::Item(..)) && r.contains(lx - at.x, ly - at.y)).map(|x| x.1);
            if hot != self.menu_hot {
                self.menu_hot = hot;
                self.paint_menu()?;
            }
        }
        let on = matches!(self.spot(x, y), Some((_, Action::Light(_))));
        if on != self.lights_hot {
            self.lights_hot = on;
            self.paint_lights()?;
        }
        let d = self.dock.at;
        let more = if self.wide { self.spread(self.reach()) } else { 0.0 };
        let on = self.has_dock && ly >= d.y && lx >= d.x - more && lx < d.right() + more && !self.anything_open();
        // Nas pontas, a dock não foge mais do que o último ícone.
        let shape = self.widen(on.then(|| lx.clamp(d.x + PAD, d.right() - PAD)))?;
        let spot = self.spot(x, y);
        self.rolled &= matches!(spot, Some((_, Action::Order(Order::Mute))));
        self.show_label(spot)?;
        Ok(shape)
    }
    /// A roda do rato: muda o som ou o brilho, ou anda no calendário. Devolve o
    /// que há a pedir ao Windows.
    pub fn wheel(&mut self, x: f32, y: f32, notches: f32) -> Result<Option<Order>> {
        if self.sliding.is_some() {
            return Ok(None);
        }
        let (month, at) = (self.month.at, (x / self.k, y / self.k));
        if self.month_open() && month.contains(at.0, at.1) {
            // Um touchpad manda muitos bocadinhos: só contam os passos inteiros.
            if notches.abs() >= 1.0 {
                self.turn(if notches > 0.0 { -1 } else { 1 })?;
            }
            return Ok(None);
        }
        let spot = self.spot(x, y);
        let order = match spot.as_ref().map(|s| &s.1) {
            Some(Action::Order(Order::Mute) | Action::Slide(Slider::Volume)) => {
                let v = (self.quick.volume + notches * 0.04).clamp(0.0, 1.0);
                (self.quick.volume, self.quick.muted) = (v, false);
                self.rolled = true;
                Order::Volume(v)
            }
            Some(Action::Slide(Slider::Brightness)) => {
                let Some(v) = self.quick.brightness else { return Ok(None) };
                let v = (v + notches * 0.05).clamp(0.0, 1.0);
                self.quick.brightness = Some(v);
                Order::Brightness(v)
            }
            _ => return Ok(None),
        };
        self.paint_panel()?;
        self.refresh_top()?;
        self.show_label(spot)?;
        Ok(Some(order))
    }
    pub fn leave(&mut self) -> Result<bool> {
        self.rolled = false;
        if std::mem::take(&mut self.lights_hot) {
            self.paint_lights()?;
        }
        self.pressed = None;
        self.show_label(None)?;
        if self.drag.is_some() {
            return Ok(false);
        }
        self.widen(None)
    }

    /// Uma ou duas palavras sobre o que está debaixo do rato.
    fn describe(&self, r: Rect, act: &Action) -> Option<String> {
        if r.y > 0.0 {
            return match act {
                Action::App(n) => self.items.get(*n).map(|i| i.name.chars().take(48).collect()),
                Action::Start => Some("Iniciar".into()),
                _ => None,
            };
        }
        let part = self.top_parts().into_iter().find(|p| p.at == r)?;
        let playing = self.song.as_ref().is_some_and(|s| s.playing);
        let t = match (&part.act, &part.look) {
            (Action::Load, Look::Ring('\u{E950}', ..)) => "Processador",
            (Action::Load, _) => "Memória",
            (Action::Music(PlayerKey::Previous), _) => "Anterior",
            (Action::Music(PlayerKey::Toggle), _) if playing => "Pausar",
            (Action::Music(PlayerKey::Toggle), _) => "Reproduzir",
            (Action::Music(PlayerKey::Next), _) => "Seguinte",
            (Action::Order(Order::Mute), _) if self.rolled => return Some(format!("Som {:.0}%", self.quick.volume * 100.0)),
            (Action::Search, _) => "Pesquisar",
            (Action::Menu(Menu::Tray(_)), _) => "Mais apps",
            (Action::Tray(n), _) => return self.tray.get(*n).map(|t| t.name.chars().take(32).collect()),
            (Action::Weather, _) => self.weather.as_ref()?.words,
            (Action::Order(Order::Mute), _) if self.quick.muted => "Repor som",
            (Action::Order(Order::Mute), _) => "Silenciar",
            (Action::Open("ms-settings:network"), _) if self.quick.wifi == Some(true) => "Wi-Fi",
            (Action::Open("ms-settings:network"), _) => "Rede",
            (Action::Open(_), _) => "Bateria",
            (Action::Control, Look::Song(_)) => "A tocar",
            (Action::Control, _) => "Centro de controlo",
            (Action::Calendar, _) => "Calendário",
            _ => return None,
        };
        Some(t.into())
    }

    fn show_label(&mut self, spot: Option<(Rect, Action)>) -> Result<()> {
        let spot = spot.filter(|_| !self.anything_open());
        let to = spot.and_then(|(r, a)| Some((self.describe(r, &a)?, r)));
        let id = to.as_ref().map(|(t, r)| (t.clone(), r.x as i32));
        if id == self.label_for {
            return Ok(());
        }
        let was = std::mem::replace(&mut self.label_for, id).is_some();
        let Some((name, r)) = to else {
            return self.label.glass.pop_out(self.motion.content_out());
        };
        let (w, h) = (self.gfx.shared.measure(&name, 12.5, 500, None).0.ceil() + 26.0, 28.0);
        let x = (r.cx() - w / 2.0).clamp(4.0, (self.size.0 - w - 4.0).max(4.0));
        // Por baixo da barra de menus; na dock, por cima do ícone já ampliado.
        let y = if r.y > 0.0 { r.y - self.art() * (self.cfg.hover_zoom - 1.0) - h - 6.0 } else { TOP + 5.0 };
        // De uma ponta à outra do ecrã não desliza: aparece no sítio novo.
        let near = was && (self.label.at.y - y).abs() < 1.0;
        self.label.at = rect(x, y, w, h);
        let at = self.px(self.label.at);
        let p = self.colors;
        self.label.layer.paint(w, h, self.k, |d| d.text(&name, d.area(), text(12.5, 500, Align::Center, p.text)))?;
        self.label.glass.pin(&self.label.holder, at.w, at.h)?;
        self.label.glass.move_to(Shape { rect: at, radius: 10.0 * self.k }, self.motion.follow().filter(|_| near))?;
        if !near {
            self.label.glass.pop_in((at.cx(), if r.y > 0.0 { at.bottom() } else { at.y }), self.motion.popover())?;
        }
        Ok(())
    }

    fn slide(&mut self, s: Slider, r: Rect, x: f32) {
        let t = track(r);
        let v = ((x / self.k - t.x - t.h / 2.0) / (t.w - t.h)).clamp(0.0, 1.0);
        match s {
            Slider::Volume => (self.quick.volume, self.quick.muted) = (v, false),
            Slider::Brightness => self.quick.brightness = Some(v),
        }
    }
    /// O pedido correspondente ao regulador que está a ser arrastado.
    pub fn slid(&self) -> Option<Order> {
        Some(match self.sliding?.0 {
            Slider::Volume => Order::Volume(self.quick.volume),
            Slider::Brightness => Order::Brightness(self.quick.brightness?),
        })
    }

    pub fn press(&mut self, x: f32, y: f32) -> Result<()> {
        self.sweep()?;
        let Some((r, act)) = self.spot(x, y) else { return Ok(()) };
        if let Action::Slide(s) = act {
            self.sliding = Some((s, r));
            self.slide(s, r, x);
            return self.paint_panel();
        }
        if let Action::App(n) = act {
            // A reciclagem fica sempre no fim.
            self.drag = self.items.get(n).filter(|i| i.key != TRASH).map(|i| Drag { key: i.key.clone(), from: (x / self.k, y / self.k), moving: false, to: n, out: false });
        }
        let time = self.motion.bloom();
        // A dock salta e os menus realçam: só o painel precisa de brilho.
        if !time.is_zero() && self.panel_open() && r.y > TOP && act != Action::Nothing {
            let sheet = &self.panel;
            let k = self.k;
            let mine = r.offset(-sheet.at.x, -sheet.at.y).scale(k);
            let at = (x - sheet.at.x * k, y - sheet.at.y * k);
            let b = bloom(&self.gfx, mine, 16.0 * k, at, self.colors.text.alpha(0.25), time)?;
            sheet.holder.Children()?.InsertAtTop(&b)?;
            self.blooms.push((sheet.holder.clone(), b, Instant::now() + time));
        }
        self.pressed = Some(act);
        Ok(())
    }

    /// Deita fora o que já se apagou e esconde o que passou do tempo.
    pub fn sweep(&mut self) -> Result<()> {
        let now = Instant::now();
        let (old, new): (Vec<_>, Vec<_>) = std::mem::take(&mut self.blooms).into_iter().partition(|b| now >= b.2);
        self.blooms = new;
        old.iter().try_for_each(|(holder, b, _)| holder.Children()?.Remove(b))?;
        if self.pods_news.as_ref().is_some_and(|p| now >= p.1) {
            self.hide_pods()?;
        }
        for s in [&self.label, &self.panel, &self.pods, &self.month, &self.menu, &self.search] {
            s.glass.tick(now)?;
        }
        Ok(())
    }

    /// O clique conta se largou onde carregou.
    pub fn release(&mut self, x: f32, y: f32) -> Option<Action> {
        if self.sliding.take().is_some() {
            return None;
        }
        let act = self.action_at(x, y);
        self.pressed.take().filter(|p| Some(p) == act.as_ref())
    }

    /// Um salto enquanto a app abre.
    pub fn hop(&self, act: &Action) -> Result<()> {
        let key = match act {
            Action::App(n) => self.items.get(*n).map(|i| i.key.as_str()),
            Action::Start => Some(START),
            _ => None,
        };
        match key.and_then(|k| self.icons.get(k)) {
            Some(i) => hop(&i.inner.cast()?, self.cfg.dock_height * 0.34 * self.k, self.motion.hop()),
            None => Ok(()),
        }
    }
}

/// Auscultadores ou coluna, pelo nome.
fn output_glyph(name: &str) -> char {
    let n = name.to_lowercase();
    let ears = ["ausc", "head", "ear", "pods", "buds", "hands-free"].iter().any(|w| n.contains(w));
    if ears { '\u{E7F6}' } else { '\u{E7F5}' }
}

/// A calha de um regulador, dentro do seu cartão.
fn track(r: Rect) -> Rect {
    rect(r.x + 12.0, r.y + 26.0, r.w - 24.0, 24.0)
}

fn gauge(d: &Painter, r: Rect, glyph: char, v: f32, col: Color, p: &Palette) {
    d.ring(r.x + 13.0, r.cy(), 8.0, 2.0, v, col, p.track);
    d.icon(glyph, rect(r.x + 3.0, 0.0, 20.0, TOP), 7.5, p.text);
    d.text(&format!("{:.0}%", v * 100.0), rect(r.x + 26.0, 0.0, 36.0, TOP), text(12.0, 500, Align::Left, p.text));
}

struct Part {
    at: Rect,
    act: Action,
    look: Look,
}
enum Look {
    Logo,
    Text(String, u16),
    Glyph(char),
    Ring(char, f32, Color),
    Song(String),
    Picture(String),
}
