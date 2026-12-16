//! Ein wissenschaftlicher Rechner für die Seitenleiste (Portierung von CalcSc).
//!
//! Bedienung wie bei einem Schul-Taschenrechner, aber für Stift und Finger gemacht: große Tasten,
//! die mit der Breite der Seitenleiste mitwachsen, und eine Anzeige, in der ein Tippen den Cursor
//! direkt an die gewünschte Stelle setzt (etwa in den Nenner eines Bruchs).

mod display;
pub(crate) mod editor;
pub(crate) mod engine;

use display::{DisplayContent, RnCalcDisplay, shown_items};
use editor::{Editor, Item, TplKind, items_to_text};
use engine::{
    Angle, CalcError, CalcMode, Env, Format, Shown, Val, decimal_form, exact_form, shown_text,
};
use gettextrs::gettext;
use gtk4::{
    Align, Button, EventControllerKey, Label, ListBox, Orientation, ScrolledWindow, Stack,
    StackTransitionType, ToggleButton, Widget, gdk, gio, glib, glib::clone, prelude::*,
    subclass::prelude::*,
};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

/// Was eine Taste tut.
#[derive(Debug, Clone, Copy)]
enum Action {
    Ins(&'static str),
    Tpl(TplKind),
    Fn(Func),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Func {
    Left,
    Right,
    Up,
    Down,
    Del,
    Ac,
    Eq,
    Sd,
    Eng,
    EngBack,
    Sto,
    Rcl,
    MPlus,
    MMinus,
    Hyp,
    Drg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Fun,
    Num,
    Op,
    Del,
    Eq,
    Mod,
}

struct KeyDef {
    label: &'static str,
    main: Action,
    shift: Option<(&'static str, Action)>,
    alpha: Option<&'static str>,
    kind: Kind,
}

const fn k(label: &'static str, main: Action) -> KeyDef {
    KeyDef {
        label,
        main,
        shift: None,
        alpha: None,
        kind: Kind::Fun,
    }
}

impl KeyDef {
    const fn s(mut self, label: &'static str, act: Action) -> Self {
        self.shift = Some((label, act));
        self
    }
    const fn a(mut self, var: &'static str) -> Self {
        self.alpha = Some(var);
        self
    }
    const fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }
}

use Action::{Fn as F, Ins as T, Tpl as P};

static FUNC_KEYS: [KeyDef; 24] = [
    k("x⁻¹", T("⁻¹")).s("x!", T("!")),
    k("nCr", T("nCr")).s("nPr", T("nPr")),
    k("□⁄□", P(TplKind::Frac)).s("a b⁄c", P(TplKind::Mixed)),
    k("√□", P(TplKind::Sqrt)).s("∛", P(TplKind::Cbrt)),
    k("x²", T("²")).s("x³", T("³")),
    k("x□", P(TplKind::Pow)).s("ˣ√", P(TplKind::Root)),
    k("log□", P(TplKind::Logb)).s("Abs", P(TplKind::Abs)),
    k("log", T("log(")).s("10ˣ", P(TplKind::Exp10)),
    k("ln", T("ln(")).s("eˣ", P(TplKind::ExpE)),
    k("(−)", T("neg")).a("A"),
    k("ENG", F(Func::Eng)).s("←ENG", F(Func::EngBack)).a("B"),
    k("hyp", F(Func::Hyp)).a("C").kind(Kind::Mod),
    k("sin", T("sin(")).s("sin⁻¹", T("asin(")).a("D"),
    k("cos", T("cos(")).s("cos⁻¹", T("acos(")).a("E"),
    k("tan", T("tan(")).s("tan⁻¹", T("atan(")).a("F"),
    k("(", T("(")).s("%", T("%")),
    k(")", T(")")).a("X"),
    k("S⇔D", F(Func::Sd)).a("Y"),
    k("RCL", F(Func::Rcl)).s("STO", F(Func::Sto)),
    k("M+", F(Func::MPlus)).s("M−", F(Func::MMinus)).a("M"),
    k("Rnd", T("Rnd(")).s("Ran#", T("Ran#")),
    k("π", T("π")).s("e", T("e")),
    k("x!", T("!")),
    k("DRG", F(Func::Drg)).kind(Kind::Mod),
];

static NUM_KEYS: [KeyDef; 20] = [
    k("7", T("7")).kind(Kind::Num),
    k("8", T("8")).kind(Kind::Num),
    k("9", T("9")).kind(Kind::Num),
    k("DEL", F(Func::Del)).kind(Kind::Del),
    k("AC", F(Func::Ac)).kind(Kind::Del),
    k("4", T("4")).kind(Kind::Num),
    k("5", T("5")).kind(Kind::Num),
    k("6", T("6")).kind(Kind::Num),
    k("×", T("×")).kind(Kind::Op),
    k("÷", T("÷")).kind(Kind::Op),
    k("1", T("1")).kind(Kind::Num),
    k("2", T("2")).kind(Kind::Num),
    k("3", T("3")).kind(Kind::Num),
    k("+", T("+")).kind(Kind::Op),
    k("−", T("-")).kind(Kind::Op),
    k("0", T("0")).kind(Kind::Num),
    k(".", T(".")).kind(Kind::Num),
    k("×10ˣ", T("E")).kind(Kind::Num),
    k("Ans", T("Ans")).kind(Kind::Num),
    k("=", F(Func::Eq)).kind(Kind::Eq),
];

#[derive(Debug, Clone)]
struct ShownState {
    val: Val,
    exact: Option<Shown>,
    decimal: bool,
    eng: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HistEntry {
    items: Vec<Item>,
    result: String,
    #[serde(default)]
    dec: Option<String>,
}

/// Was zwischen zwei Sitzungen erhalten bleibt.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Persisted {
    mode: CalcMode,
    ans: Val,
    vars: BTreeMap<String, Val>,
    history: Vec<HistEntry>,
}

const HISTORY_MAX: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    Sto,
    Rcl,
}

#[derive(Default)]
struct State {
    ed: Editor,
    mode: CalcMode,
    ans: Val,
    vars: BTreeMap<String, Val>,
    shown: Option<ShownState>,
    error: Option<String>,
    shift: bool,
    alpha: bool,
    hyp: bool,
    pending: Option<Pending>,
    history: Vec<HistEntry>,
    replay: i32,
    flash: Option<String>,
}

fn error_text(e: CalcError) -> String {
    match e {
        CalcError::Syntax => gettext("Syntax error"),
        CalcError::Math => gettext("Math error"),
        CalcError::Stack => gettext("Too deeply nested"),
    }
}

impl State {
    fn env(&self) -> Env {
        Env {
            ans: self.ans,
            vars: self.vars.clone(),
            mode: self.mode,
        }
    }

    fn evaluate(&mut self) -> Option<Val> {
        let tokens = self.ed.tokens();
        use rand::RngExt;
        let mut rng = || rand::rng().random::<f64>();
        match engine::run(&tokens, &self.env(), &mut rng) {
            Ok(v) => {
                self.error = None;
                Some(v)
            }
            Err(e) => {
                self.error = Some(error_text(e));
                self.shown = None;
                None
            }
        }
    }

    fn shown_of(&self, v: Val, tokens: &[String]) -> ShownState {
        ShownState {
            val: v,
            exact: exact_form(&v, &self.mode, tokens),
            decimal: false,
            eng: None,
        }
    }

    fn equals(&mut self) {
        if self.ed.is_empty() {
            return;
        }
        let tokens = self.ed.tokens();
        let Some(v) = self.evaluate() else { return };
        self.ans = v;
        let shown = self.shown_of(v, &tokens);
        let text = shown_text(
            &shown
                .exact
                .clone()
                .unwrap_or_else(|| decimal_form(v.x, &self.mode, None)),
        );
        let dec = shown
            .exact
            .as_ref()
            .map(|_| shown_text(&decimal_form(v.x, &self.mode, None)));
        self.shown = Some(shown);
        if self.history.last().is_none_or(|h| h.items != self.ed.root) {
            self.history.push(HistEntry {
                items: self.ed.root.clone(),
                result: text,
                dec,
            });
            if self.history.len() > HISTORY_MAX {
                self.history.remove(0);
            }
        }
        self.replay = -1;
    }

    /// Nach einem Ergebnis: Rechenzeichen rechnen mit Ans weiter, alles andere beginnt neu.
    fn before_insert(&mut self, t: &str) {
        if self.shown.is_none() && self.error.is_none() {
            return;
        }
        let continues = matches!(
            t,
            "+" | "-" | "×" | "÷" | "²" | "³" | "⁻¹" | "!" | "%" | "^(" | "nCr" | "nPr"
        );
        self.ed.clear();
        if continues {
            self.ed.insert("Ans");
        }
        self.shown = None;
        self.error = None;
    }

    fn back_to_input(&mut self) {
        self.shown = None;
        self.error = None;
    }

    fn current_value(&mut self) -> Option<Val> {
        if !self.ed.is_empty() && self.shown.is_none() {
            self.equals();
            return self.shown.as_ref().map(|s| s.val);
        }
        Some(self.shown.as_ref().map(|s| s.val).unwrap_or(self.ans))
    }

    fn act(&mut self, a: Action) {
        match a {
            Action::Ins(t) => {
                let mut t = t.to_string();
                if self.hyp
                    && matches!(
                        t.as_str(),
                        "sin(" | "cos(" | "tan(" | "asin(" | "acos(" | "atan("
                    )
                {
                    t = t.replace('(', "h(");
                }
                self.hyp = false;
                self.before_insert(&t);
                self.ed.insert(&t);
            }
            Action::Tpl(kind) => {
                if self.shown.is_some() || self.error.is_some() {
                    let keeps_ans = matches!(kind, TplKind::Pow | TplKind::Frac | TplKind::Root);
                    self.ed.clear();
                    if keeps_ans {
                        self.ed.insert("Ans");
                    }
                    self.back_to_input();
                }
                self.ed.insert_tpl(kind);
            }
            Action::Fn(f) => self.func(f),
        }
    }

    fn func(&mut self, f: Func) {
        match f {
            Func::Left | Func::Right => {
                if self.shown.is_some() || self.error.is_some() {
                    self.back_to_input();
                    let len = self.ed.root.len();
                    self.ed
                        .set_cursor(vec![], if f == Func::Left { len } else { 0 });
                    return;
                }
                if f == Func::Left {
                    self.ed.left()
                } else {
                    self.ed.right()
                }
            }
            Func::Up | Func::Down => {
                if self.shown.is_none() && self.error.is_none() && self.ed.vertical(f == Func::Up) {
                    return;
                }
                if self.history.is_empty() {
                    return;
                }
                // Frühere Rechnungen zurückholen.
                self.replay = if f == Func::Up {
                    (self.replay + 1).min(self.history.len() as i32 - 1)
                } else {
                    (self.replay - 1).max(-1)
                };
                self.back_to_input();
                if self.replay < 0 {
                    self.ed.clear();
                    return;
                }
                let idx = self.history.len() - 1 - self.replay as usize;
                self.ed.load(self.history[idx].items.clone());
            }
            Func::Del => {
                if self.shown.is_some() || self.error.is_some() {
                    self.back_to_input();
                    return;
                }
                self.ed.del();
            }
            Func::Ac => {
                self.ed.clear();
                self.back_to_input();
                self.pending = None;
                self.hyp = false;
                self.replay = -1;
            }
            Func::Eq => self.equals(),
            Func::Sd => {
                if let Some(s) = &mut self.shown {
                    if s.exact.is_some() {
                        s.decimal = !s.decimal;
                        s.eng = None;
                    }
                } else if !self.ed.is_empty() {
                    self.equals();
                    if let Some(s) = &mut self.shown {
                        s.decimal = true;
                    }
                }
            }
            Func::Eng | Func::EngBack => {
                if self.shown.is_none() {
                    self.equals();
                }
                if let Some(s) = &mut self.shown {
                    s.eng = Some(match s.eng {
                        None => 0,
                        Some(e) => e + if f == Func::Eng { 1 } else { -1 },
                    });
                }
            }
            Func::Hyp => self.hyp = !self.hyp,
            Func::Sto | Func::Rcl => {
                let p = if f == Func::Sto {
                    Pending::Sto
                } else {
                    Pending::Rcl
                };
                self.pending = if self.pending == Some(p) {
                    None
                } else {
                    Some(p)
                };
            }
            Func::MPlus | Func::MMinus => {
                let Some(v) = self.current_value() else {
                    return;
                };
                let m = self.vars.get("M").copied().unwrap_or_default();
                let tokens = ["Ans".to_string()];
                let env = Env {
                    ans: v,
                    vars: BTreeMap::from([("M".to_string(), m)]),
                    mode: self.mode,
                };
                let op = if f == Func::MPlus { "+" } else { "-" };
                let toks = ["var:M".to_string(), op.to_string(), tokens[0].clone()];
                if let Ok(nm) = engine::run(&toks, &env, &mut || 0.0) {
                    self.vars.insert("M".into(), nm);
                    self.flash = Some(format!("M = {}", self.value_text(&nm)));
                }
            }
            Func::Drg => {
                self.mode.angle = match self.mode.angle {
                    Angle::Deg => Angle::Rad,
                    Angle::Rad => Angle::Gra,
                    Angle::Gra => Angle::Deg,
                };
            }
        }
    }

    fn value_text(&self, v: &Val) -> String {
        shown_text(
            &exact_form(v, &self.mode, &[]).unwrap_or_else(|| decimal_form(v.x, &self.mode, None)),
        )
    }

    fn press(&mut self, def: &KeyDef) {
        self.flash = None;
        // STO/RCL warten auf einen Buchstaben: die nächste Taste mit Variable gilt als dieser.
        if let (Some(p), Some(name)) = (self.pending, def.alpha) {
            match p {
                Pending::Sto => {
                    if let Some(v) = self.current_value() {
                        self.vars.insert(name.to_string(), v);
                        self.flash = Some(format!("{} → {name}", self.value_text(&v)));
                    }
                }
                Pending::Rcl => {
                    let v = self.vars.get(name).copied().unwrap_or_default();
                    self.ed.load(vec![Item::T(format!("var:{name}"))]);
                    self.shown = Some(self.shown_of(v, &[]));
                    self.error = None;
                }
            }
            self.pending = None;
            self.shift = false;
            self.alpha = false;
            return;
        }
        self.pending = None;
        if self.alpha {
            self.alpha = false;
            if let Some(name) = def.alpha {
                let t = format!("var:{name}");
                self.before_insert(&t);
                self.ed.insert(&t);
            }
            return;
        }
        let a = match (self.shift, def.shift) {
            (true, Some((_, act))) => act,
            _ => def.main,
        };
        self.shift = false;
        self.act(a);
    }

    fn status(&self) -> String {
        let mut flags: Vec<String> = Vec::new();
        if self.shift {
            flags.push("SHIFT".into());
        }
        if self.alpha {
            flags.push("ALPHA".into());
        }
        if self.hyp {
            flags.push("hyp".into());
        }
        match self.pending {
            Some(Pending::Sto) => flags.push("STO".into()),
            Some(Pending::Rcl) => flags.push("RCL".into()),
            None => {}
        }
        if self.vars.get("M").is_some_and(|m| m.x != 0.0) {
            flags.push("M".into());
        }
        flags.push(
            match self.mode.angle {
                Angle::Deg => "DEG",
                Angle::Rad => "RAD",
                Angle::Gra => "GRA",
            }
            .into(),
        );
        if self.mode.math {
            flags.push("Math".into());
        }
        if let Some(f) = &self.flash {
            return format!("{f}   {}", flags.join(" "));
        }
        flags.join("  ")
    }

    fn display_content(&self) -> DisplayContent {
        let result = self.shown.as_ref().map(|s| {
            let shown = match (&s.exact, s.decimal, s.eng) {
                (_, _, Some(eng)) => decimal_form(s.val.x, &self.mode, Some(eng)),
                (Some(e), false, None) => e.clone(),
                _ => decimal_form(s.val.x, &self.mode, None),
            };
            shown_items(&shown)
        });
        let editing = self.shown.is_none() && self.error.is_none();
        DisplayContent {
            input: self.ed.root.clone(),
            cursor: editing.then(|| (self.ed.path.clone(), self.ed.i)),
            result,
            error: self.error.clone(),
            status: self.status(),
        }
    }

    fn result_text(&self) -> Option<String> {
        let s = self.shown.as_ref()?;
        let shown = match (&s.exact, s.decimal, s.eng) {
            (_, _, Some(eng)) => decimal_form(s.val.x, &self.mode, Some(eng)),
            (Some(e), false, None) => e.clone(),
            _ => decimal_form(s.val.x, &self.mode, None),
        };
        Some(shown_text(&shown))
    }
}

/// Eine Wahl im Modus-Menü: Beschriftung, was sie setzt, und ob sie gerade gilt.
type ModeChoice = (
    String,
    Box<dyn Fn(&mut CalcMode)>,
    Box<dyn Fn(&CalcMode) -> bool>,
);

mod imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct RnCalculator {
        pub(super) state: Rc<RefCell<State>>,
        pub(super) display: RnCalcDisplay,
        pub(super) stack: Stack,
        pub(super) history_list: ListBox,
        pub(super) shift_button: ToggleButton,
        pub(super) alpha_button: ToggleButton,
        pub(super) history_button: ToggleButton,
        pub(super) key_buttons: RefCell<Vec<(Button, &'static KeyDef)>>,
        pub(super) settings: RefCell<Option<gio::Settings>>,
        pub(super) size_class: Cell<u8>,
        /// Das Steuerfeld mit SHIFT, ALPHA, Steuerkreuz, Modus, Verlauf und Kopieren.
        pub(super) ctrl: RefCell<Option<gtk4::Grid>>,
        pub(super) updating: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnCalculator {
        const NAME: &'static str = "RnCalculator";
        type Type = super::RnCalculator;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("calculator");
        }
    }

    impl ObjectImpl for RnCalculator {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build();
        }

        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for RnCalculator {
        fn measure(&self, orientation: Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                Orientation::Horizontal => (200, 320, -1, -1),
                _ => (420, 800, -1, -1),
            }
        }

        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::ConstantSize
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let _ = baseline;
            self.obj().allocate_parts(width, height);
            // Schrift und Abstände der Tasten wachsen mit der Breite der Seitenleiste.
            let class = match width {
                ..=320 => 0,
                321..=430 => 1,
                431..=560 => 2,
                _ => 3,
            };
            if class != self.size_class.get() {
                self.size_class.set(class);
                let obj = self.obj().clone();
                glib::idle_add_local_once(move || {
                    for (n, c) in ["calc-xs", "calc-s", "calc-m", "calc-l"].iter().enumerate() {
                        if n as u8 == obj.imp().size_class.get() {
                            obj.add_css_class(c);
                        } else {
                            obj.remove_css_class(c);
                        }
                    }
                });
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct RnCalculator(ObjectSubclass<imp::RnCalculator>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnCalculator {
    fn default() -> Self {
        glib::Object::new()
    }
}

fn key_button(def: &'static KeyDef) -> Button {
    let b = Button::new();
    b.add_css_class("calc-key");
    b.add_css_class(match def.kind {
        Kind::Fun => "calc-fun",
        Kind::Num => "calc-num",
        Kind::Op => "calc-op",
        Kind::Del => "calc-del",
        Kind::Eq => "calc-eq",
        Kind::Mod => "calc-mod",
    });
    b.set_hexpand(true);
    b.set_vexpand(true);
    b.set_focus_on_click(false);
    b.set_can_focus(false);

    let vbox = gtk4::Box::new(Orientation::Vertical, 0);
    vbox.set_valign(Align::Center);
    let top = gtk4::Box::new(Orientation::Horizontal, 2);
    top.set_halign(Align::Fill);
    let shift = Label::new(def.shift.map(|s| s.0));
    shift.add_css_class("calc-shift-label");
    shift.set_hexpand(true);
    shift.set_halign(Align::Start);
    let alpha = Label::new(def.alpha);
    alpha.add_css_class("calc-alpha-label");
    alpha.set_halign(Align::End);
    top.append(&shift);
    top.append(&alpha);
    let main = Label::new(Some(def.label));
    main.add_css_class("calc-main-label");
    if def.shift.is_some() || def.alpha.is_some() {
        vbox.append(&top);
    }
    vbox.append(&main);
    b.set_child(Some(&vbox));
    b
}

/// Rand um den Rechner.
const MARGIN: i32 = 8;
/// Abstand zwischen Anzeige, Steuerfeld und Tasten.
const GAP: i32 = 6;
/// Anteil der Höhe, den die Anzeige bekommt, und ihre Grenzen.
const DISPLAY_SHARE: f64 = 0.22;
const DISPLAY_MIN_HEIGHT: f64 = 110.0;
const DISPLAY_MAX_HEIGHT: f64 = 260.0;
/// Höhen in Einheiten: das Steuerfeld, eine Reihe Funktionstasten, eine Reihe Zifferntasten.
const CTRL_UNITS: f64 = 2.6;
const FUNC_ROW_UNITS: f64 = 1.0;
const NUM_ROW_UNITS: f64 = 1.2;
/// Zeilen im Tastenraster pro Einheit, damit Funktions- und Zifferntasten im Verhältnis
/// `FUNC_ROW_UNITS : NUM_ROW_UNITS` stehen.
const FUNC_ROW_SPAN: i32 = 10;
const NUM_ROW_SPAN: i32 = 12;
/// Feste Abstände im Tastenbereich: je drei in den beiden Rastern und einer dazwischen.
const KEYS_SPACING: f64 = 3.0 * 5.0 + 6.0 + 3.0 * 5.0;
/// Zifferntasten werden höchstens so hoch wie dieses Vielfache ihrer Breite.
const NUM_KEY_MAX_RATIO: f64 = 1.15;
/// Kleinste Höhe einer Einheit.
const MIN_UNIT: f64 = 26.0;

/// Aufteilung der Höhe: Anzeige, Steuerfeld und Tastenbereich.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PartHeights {
    display: i32,
    ctrl: i32,
    keys: i32,
}

/// Teilt die Höhe des Rechners auf. Die Anzeige bekommt einen festen Anteil, Steuerfeld und
/// Tasten füllen den Rest ohne Lücke. Nur wenn die Tasten dabei deutlich höher als breit würden,
/// bleiben sie bei dieser Grenze, und die Anzeige bekommt den übrigen Platz.
fn part_heights(width: i32, height: i32) -> PartHeights {
    let w = (width - 2 * MARGIN).max(0) as f64;
    let h = (height - 2 * MARGIN).max(0) as f64;
    let display = (h * DISPLAY_SHARE).clamp(DISPLAY_MIN_HEIGHT, DISPLAY_MAX_HEIGHT);
    let rest = h - display - 2.0 * GAP as f64 - KEYS_SPACING;
    let units = CTRL_UNITS + 4.0 * FUNC_ROW_UNITS + 4.0 * NUM_ROW_UNITS;
    let num_col = (w - 4.0 * 5.0) / 5.0;
    let max_unit = num_col * NUM_KEY_MAX_RATIO / NUM_ROW_UNITS;
    let unit = (rest / units).min(max_unit).max(MIN_UNIT);
    let ctrl = (unit * CTRL_UNITS).round();
    let keys = (unit * 4.0 * (FUNC_ROW_UNITS + NUM_ROW_UNITS) + KEYS_SPACING).round();
    let display = (h - 2.0 * GAP as f64 - ctrl - keys).max(DISPLAY_MIN_HEIGHT.min(display));
    PartHeights {
        display: display.round() as i32,
        ctrl: ctrl as i32,
        keys: keys as i32,
    }
}

impl RnCalculator {
    /// Ordnet Anzeige, Steuerfeld und Tasten untereinander an.
    fn allocate_parts(&self, width: i32, height: i32) {
        let imp = self.imp();
        let p = part_heights(width, height);
        let w = (width - 2 * MARGIN).max(0);
        // GTK erwartet, dass Kinder vor der Zuteilung gemessen werden.
        for child in [
            imp.display.upcast_ref::<Widget>(),
            imp.stack.upcast_ref::<Widget>(),
        ] {
            let _ = child.measure(Orientation::Horizontal, -1);
            let _ = child.measure(Orientation::Vertical, w);
        }
        if let Some(ctrl) = imp.ctrl.borrow().as_ref() {
            let _ = ctrl.measure(Orientation::Horizontal, -1);
            let _ = ctrl.measure(Orientation::Vertical, w);
        }
        let mut y = MARGIN;
        imp.display
            .size_allocate(&gtk4::Allocation::new(MARGIN, y, w, p.display), -1);
        y += p.display + GAP;
        if let Some(ctrl) = imp.ctrl.borrow().as_ref() {
            ctrl.size_allocate(&gtk4::Allocation::new(MARGIN, y, w, p.ctrl), -1);
        }
        y += p.ctrl + GAP;
        let keys_h = (height - MARGIN - y).max(p.keys.min(height));
        imp.stack
            .size_allocate(&gtk4::Allocation::new(MARGIN, y, w, keys_h), -1);
    }

    fn build(&self) {
        let imp = self.imp();
        self.set_focusable(true);
        self.add_css_class("calculator");

        // Anzeige
        imp.display.add_css_class("calc-display");
        imp.display.set_parent(self);

        // Steuerfeld: links SHIFT und ALPHA, in der Mitte das Steuerkreuz, rechts Modus, Verlauf
        // und Kopieren. Das Raster hat sechs gleich hohe Zeilen, damit die Tasten links (je drei
        // Zeilen), die Pfeile (je zwei) und die Knöpfe rechts (je zwei) sauber aneinanderstoßen.
        let ctrl = gtk4::Grid::new();
        ctrl.add_css_class("calc-ctrl");
        ctrl.set_row_homogeneous(true);
        ctrl.set_column_homogeneous(true);
        ctrl.set_row_spacing(4);
        ctrl.set_column_spacing(4);
        imp.shift_button.set_label("SHIFT");
        imp.shift_button.add_css_class("calc-shift");
        imp.shift_button
            .set_tooltip_text(Some(&gettext("Second function (yellow)")));
        imp.alpha_button.set_label("ALPHA");
        imp.alpha_button.add_css_class("calc-alpha");
        imp.alpha_button
            .set_tooltip_text(Some(&gettext("Variables (pink)")));
        for b in [&imp.shift_button, &imp.alpha_button] {
            b.set_focus_on_click(false);
        }
        ctrl.attach(&imp.shift_button, 0, 0, 2, 3);
        ctrl.attach(&imp.alpha_button, 0, 3, 2, 3);

        // Steuerkreuz
        for (icon, f, tip, class, col, row) in [
            (
                "go-up-symbolic",
                Func::Up,
                gettext("Up: numerator or previous calculation"),
                "calc-dpad-up",
                3,
                0,
            ),
            (
                "go-previous-symbolic",
                Func::Left,
                gettext("Left"),
                "calc-dpad-left",
                2,
                2,
            ),
            (
                "go-next-symbolic",
                Func::Right,
                gettext("Right"),
                "calc-dpad-right",
                4,
                2,
            ),
            (
                "go-down-symbolic",
                Func::Down,
                gettext("Down: denominator or next calculation"),
                "calc-dpad-down",
                3,
                4,
            ),
        ] {
            let b = Button::from_icon_name(icon);
            b.set_tooltip_text(Some(&tip));
            b.set_focus_on_click(false);
            b.add_css_class("calc-dpad");
            b.add_css_class(class);
            b.connect_clicked(clone!(
                #[weak(rename_to = calc)]
                self,
                move |_| calc.do_action(Action::Fn(f))
            ));
            ctrl.attach(&b, col, row, 1, 2);
        }
        let dpad_center = gtk4::Box::new(Orientation::Horizontal, 0);
        dpad_center.add_css_class("calc-dpad-center");
        ctrl.attach(&dpad_center, 3, 2, 1, 2);

        let mode_button = gtk4::MenuButton::new();
        mode_button.set_icon_name("settings-symbolic");
        mode_button.set_tooltip_text(Some(&gettext("Calculator Mode")));
        mode_button.set_popover(Some(&self.build_mode_popover()));
        ctrl.attach(&mode_button, 5, 0, 2, 2);

        imp.history_button
            .set_icon_name("document-open-recent-symbolic");
        imp.history_button
            .set_tooltip_text(Some(&gettext("History")));
        imp.history_button.set_focus_on_click(false);
        ctrl.attach(&imp.history_button, 5, 2, 2, 2);

        let copy = Button::from_icon_name("clipboard-copy-symbolic");
        copy.set_tooltip_text(Some(&gettext("Copy result")));
        copy.set_focus_on_click(false);
        copy.connect_clicked(clone!(
            #[weak(rename_to = calc)]
            self,
            move |_| calc.copy_result()
        ));
        ctrl.attach(&copy, 5, 4, 2, 2);
        ctrl.set_parent(self);

        // Tasten. Ein Raster mit gleich hohen Zeilen, in dem die Funktionstasten und die
        // Zifferntasten so viele Zeilen überspannen, dass ihre Höhen im festen Verhältnis stehen.
        let keys = gtk4::Grid::new();
        keys.set_row_homogeneous(true);
        let fgrid = gtk4::Grid::new();
        fgrid.add_css_class("calc-grid");
        fgrid.set_row_homogeneous(true);
        fgrid.set_column_homogeneous(true);
        fgrid.set_hexpand(true);
        fgrid.set_margin_bottom(6);
        let ngrid = gtk4::Grid::new();
        ngrid.add_css_class("calc-grid");
        ngrid.set_row_homogeneous(true);
        ngrid.set_column_homogeneous(true);
        ngrid.set_hexpand(true);
        let mut buttons = Vec::new();
        for (n, def) in FUNC_KEYS.iter().enumerate() {
            let b = key_button(def);
            fgrid.attach(&b, (n % 6) as i32, (n / 6) as i32, 1, 1);
            buttons.push((b, def));
        }
        for (n, def) in NUM_KEYS.iter().enumerate() {
            let b = key_button(def);
            ngrid.attach(&b, (n % 5) as i32, (n / 5) as i32, 1, 1);
            buttons.push((b, def));
        }
        for (b, def) in &buttons {
            let def: &'static KeyDef = def;
            b.connect_clicked(clone!(
                #[weak(rename_to = calc)]
                self,
                move |_| calc.press(def)
            ));
        }
        *imp.key_buttons.borrow_mut() = buttons;
        keys.attach(&fgrid, 0, 0, 1, 4 * FUNC_ROW_SPAN);
        keys.attach(&ngrid, 0, 4 * FUNC_ROW_SPAN, 1, 4 * NUM_ROW_SPAN);
        *imp.ctrl.borrow_mut() = Some(ctrl);

        // Verlauf
        let hist_scroller = ScrolledWindow::new();
        hist_scroller.set_vexpand(true);
        hist_scroller.set_hscrollbar_policy(gtk4::PolicyType::Never);
        imp.history_list.add_css_class("boxed-list");
        imp.history_list.add_css_class("calc-history");
        imp.history_list
            .set_selection_mode(gtk4::SelectionMode::None);
        imp.history_list.set_valign(Align::Start);
        imp.history_list.set_margin_top(2);
        imp.history_list.set_margin_bottom(6);
        hist_scroller.set_child(Some(&imp.history_list));
        let hist_box = gtk4::Box::new(Orientation::Vertical, 6);
        let clear = Button::with_label(&gettext("Clear History"));
        clear.add_css_class("flat");
        clear.set_halign(Align::End);
        clear.connect_clicked(clone!(
            #[weak(rename_to = calc)]
            self,
            move |_| {
                calc.imp().state.borrow_mut().history.clear();
                calc.persist();
                calc.rebuild_history();
            }
        ));
        hist_box.append(&hist_scroller);
        hist_box.append(&clear);

        imp.stack
            .set_transition_type(StackTransitionType::Crossfade);
        imp.stack.set_transition_duration(120);
        imp.stack.add_named(&keys, Some("keys"));
        imp.stack.add_named(&hist_box, Some("history"));
        imp.stack.set_parent(self);

        imp.history_button.connect_toggled(clone!(
            #[weak(rename_to = calc)]
            self,
            move |b| {
                if b.is_active() {
                    calc.rebuild_history();
                    calc.imp().stack.set_visible_child_name("history");
                } else {
                    calc.imp().stack.set_visible_child_name("keys");
                }
            }
        ));
        imp.shift_button.connect_toggled(clone!(
            #[weak(rename_to = calc)]
            self,
            move |b| {
                if calc.imp().updating.get() {
                    return;
                }
                {
                    let mut st = calc.imp().state.borrow_mut();
                    st.shift = b.is_active();
                    if st.shift {
                        st.alpha = false;
                    }
                }
                calc.paint();
            }
        ));
        imp.alpha_button.connect_toggled(clone!(
            #[weak(rename_to = calc)]
            self,
            move |b| {
                if calc.imp().updating.get() {
                    return;
                }
                {
                    let mut st = calc.imp().state.borrow_mut();
                    st.alpha = b.is_active();
                    if st.alpha {
                        st.shift = false;
                    }
                }
                calc.paint();
            }
        ));

        imp.display.connect_tap(clone!(
            #[weak(rename_to = calc)]
            self,
            move |pos, on_result| {
                {
                    let mut st = calc.imp().state.borrow_mut();
                    if on_result {
                        // Antippen des Ergebnisses wechselt zwischen exakter und dezimaler Form.
                        if st.shown.is_some() {
                            st.func(Func::Sd);
                        }
                    } else if let Some((path, i)) = pos {
                        st.back_to_input();
                        st.ed.set_cursor(path, i);
                    } else if st.shown.is_some() || st.error.is_some() {
                        st.back_to_input();
                    }
                }
                calc.paint();
            }
        ));

        let key_ctrl = EventControllerKey::new();
        key_ctrl.connect_key_pressed(clone!(
            #[weak(rename_to = calc)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, modifiers| calc.handle_key(key, modifiers)
        ));
        self.add_controller(key_ctrl);

        self.paint();
    }

    /// Lädt den gespeicherten Zustand und speichert ihn künftig in den Einstellungen.
    pub(crate) fn init(&self, settings: &gio::Settings) {
        let saved: Persisted =
            serde_json::from_str(&settings.string("calculator-state")).unwrap_or_default();
        {
            let mut st = self.imp().state.borrow_mut();
            st.mode = saved.mode;
            st.ans = saved.ans;
            st.vars = saved.vars;
            st.history = saved.history;
            st.replay = -1;
        }
        *self.imp().settings.borrow_mut() = Some(settings.clone());
        self.paint();
    }

    fn persist(&self) {
        let Some(settings) = self.imp().settings.borrow().clone() else {
            return;
        };
        let st = self.imp().state.borrow();
        let p = Persisted {
            mode: st.mode,
            ans: st.ans,
            vars: st.vars.clone(),
            history: st.history.clone(),
        };
        if let Ok(json) = serde_json::to_string(&p)
            && let Err(e) = settings.set_string("calculator-state", &json)
        {
            tracing::warn!("Saving the calculator state failed, Err: {e:?}");
        }
    }

    fn press(&self, def: &'static KeyDef) {
        self.imp().state.borrow_mut().press(def);
        self.after_change();
    }

    fn do_action(&self, a: Action) {
        {
            let mut st = self.imp().state.borrow_mut();
            st.flash = None;
            st.act(a);
        }
        self.after_change();
    }

    fn after_change(&self) {
        self.paint();
        self.persist();
        if self.imp().history_button.is_active() {
            self.rebuild_history();
        }
    }

    fn paint(&self) {
        let imp = self.imp();
        let st = imp.state.borrow();
        imp.display.set_content(st.display_content());
        imp.updating.set(true);
        imp.shift_button.set_active(st.shift);
        imp.alpha_button.set_active(st.alpha);
        imp.updating.set(false);
        for c in ["shift-on", "alpha-on"] {
            self.remove_css_class(c);
        }
        if st.shift {
            self.add_css_class("shift-on");
        }
        if st.alpha || st.pending.is_some() {
            self.add_css_class("alpha-on");
        }
        for (b, def) in imp.key_buttons.borrow().iter() {
            let dim = (st.shift
                && def.shift.is_none()
                && !matches!(def.kind, Kind::Num | Kind::Op | Kind::Eq | Kind::Del))
                || ((st.alpha || st.pending.is_some()) && def.alpha.is_none());
            if dim {
                b.add_css_class("dim");
            } else {
                b.remove_css_class("dim");
            }
        }
    }

    fn copy_result(&self) {
        let text = {
            let st = self.imp().state.borrow();
            st.result_text()
                .unwrap_or_else(|| items_to_text(&st.ed.root))
        };
        if !text.is_empty() {
            self.clipboard().set_text(&text);
            self.imp().state.borrow_mut().flash = Some(gettext("Copied"));
            self.paint();
        }
    }

    fn rebuild_history(&self) {
        let imp = self.imp();
        while let Some(row) = imp.history_list.first_child() {
            imp.history_list.remove(&row);
        }
        let st = imp.state.borrow();
        if st.history.is_empty() {
            let l = Label::new(Some(&gettext("No calculations yet")));
            l.add_css_class("dim-label");
            l.set_margin_top(18);
            l.set_margin_bottom(18);
            imp.history_list.append(&l);
            return;
        }
        for (idx, h) in st.history.iter().enumerate().rev() {
            let row = gtk4::Box::new(Orientation::Vertical, 2);
            row.add_css_class("calc-hist-row");
            let expr = Label::new(Some(&items_to_text(&h.items)));
            expr.set_halign(Align::Start);
            expr.set_wrap(true);
            expr.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            expr.set_xalign(0.0);
            let res_text = match &h.dec {
                Some(d) => format!("= {}  ≈ {d}", h.result),
                None => format!("= {}", h.result),
            };
            let res = Label::new(Some(&res_text));
            res.set_halign(Align::End);
            res.set_wrap(true);
            res.add_css_class("calc-hist-result");
            row.append(&expr);
            row.append(&res);
            let button = Button::new();
            button.add_css_class("flat");
            button.set_child(Some(&row));
            button.set_tooltip_text(Some(&gettext("Load this calculation")));
            button.connect_clicked(clone!(
                #[weak(rename_to = calc)]
                self,
                move |_| {
                    {
                        let mut st = calc.imp().state.borrow_mut();
                        if let Some(h) = st.history.get(idx).cloned() {
                            st.back_to_input();
                            st.ed.load(h.items);
                        }
                    }
                    calc.imp().history_button.set_active(false);
                    calc.paint();
                }
            ));
            imp.history_list.append(&button);
        }
    }

    fn build_mode_popover(&self) -> gtk4::Popover {
        let pop = gtk4::Popover::new();
        let b = gtk4::Box::new(Orientation::Vertical, 10);
        b.set_margin_start(8);
        b.set_margin_end(8);
        b.set_margin_top(8);
        b.set_margin_bottom(8);

        let row = |title: String, entries: Vec<ModeChoice>| {
            let col = gtk4::Box::new(Orientation::Vertical, 4);
            let l = Label::new(Some(&title));
            l.set_halign(Align::Start);
            l.add_css_class("heading");
            col.append(&l);
            let line = gtk4::Box::new(Orientation::Horizontal, 0);
            line.add_css_class("linked");
            line.set_homogeneous(true);
            let mut group: Option<ToggleButton> = None;
            for (label, set, is) in entries {
                let t = ToggleButton::with_label(&label);
                if let Some(g) = &group {
                    t.set_group(Some(g));
                } else {
                    group = Some(t.clone());
                }
                t.set_active(is(&self.imp().state.borrow().mode));
                t.connect_toggled(clone!(
                    #[weak(rename_to = calc)]
                    self,
                    move |t| {
                        if t.is_active() {
                            set(&mut calc.imp().state.borrow_mut().mode);
                            calc.refresh_shown();
                        }
                    }
                ));
                line.append(&t);
            }
            col.append(&line);
            b.append(&col);
        };

        row(
            gettext("Angle"),
            vec![
                (
                    "Deg".into(),
                    Box::new(|m| m.angle = Angle::Deg),
                    Box::new(|m| m.angle == Angle::Deg),
                ),
                (
                    "Rad".into(),
                    Box::new(|m| m.angle = Angle::Rad),
                    Box::new(|m| m.angle == Angle::Rad),
                ),
                (
                    "Gra".into(),
                    Box::new(|m| m.angle = Angle::Gra),
                    Box::new(|m| m.angle == Angle::Gra),
                ),
            ],
        );
        row(
            gettext("Number Format"),
            vec![
                (
                    "Norm 1".into(),
                    Box::new(|m| m.format = Format::Norm1),
                    Box::new(|m| m.format == Format::Norm1),
                ),
                (
                    "Norm 2".into(),
                    Box::new(|m| m.format = Format::Norm2),
                    Box::new(|m| m.format == Format::Norm2),
                ),
                (
                    "Fix".into(),
                    Box::new(|m| m.format = Format::Fix),
                    Box::new(|m| m.format == Format::Fix),
                ),
                (
                    "Sci".into(),
                    Box::new(|m| m.format = Format::Sci),
                    Box::new(|m| m.format == Format::Sci),
                ),
            ],
        );
        row(
            gettext("Output"),
            vec![
                (
                    gettext("Exact"),
                    Box::new(|m| m.math = true),
                    Box::new(|m| m.math),
                ),
                (
                    gettext("Decimal"),
                    Box::new(|m| m.math = false),
                    Box::new(|m| !m.math),
                ),
            ],
        );
        row(
            gettext("Fractions"),
            vec![
                (
                    gettext("Improper"),
                    Box::new(|m| m.mixed = false),
                    Box::new(|m| !m.mixed),
                ),
                (
                    gettext("Mixed"),
                    Box::new(|m| m.mixed = true),
                    Box::new(|m| m.mixed),
                ),
            ],
        );

        let digits_box = gtk4::Box::new(Orientation::Horizontal, 8);
        let dl = Label::new(Some(&gettext("Digits for Fix / Sci")));
        dl.set_hexpand(true);
        dl.set_halign(Align::Start);
        let spin = gtk4::SpinButton::with_range(0.0, 9.0, 1.0);
        spin.set_value(self.imp().state.borrow().mode.digits as f64);
        spin.connect_value_changed(clone!(
            #[weak(rename_to = calc)]
            self,
            move |s| {
                calc.imp().state.borrow_mut().mode.digits = s.value() as u32;
                calc.refresh_shown();
            }
        ));
        digits_box.append(&dl);
        digits_box.append(&spin);
        b.append(&digits_box);

        pop.set_child(Some(&b));
        pop
    }

    /// Nach einer Moduswahl das gezeigte Ergebnis neu darstellen.
    fn refresh_shown(&self) {
        {
            let mut st = self.imp().state.borrow_mut();
            if st.shown.is_some() {
                st.equals();
            }
        }
        self.paint();
        self.persist();
    }

    fn handle_key(&self, key: gdk::Key, modifiers: gdk::ModifierType) -> glib::Propagation {
        if modifiers.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK) {
            if modifiers.contains(gdk::ModifierType::CONTROL_MASK)
                && matches!(key, gdk::Key::c | gdk::Key::C)
            {
                self.copy_result();
                return glib::Propagation::Stop;
            }
            return glib::Propagation::Proceed;
        }
        let action = match key {
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::equal => Some(F(Func::Eq)),
            gdk::Key::BackSpace => Some(F(Func::Del)),
            gdk::Key::Delete | gdk::Key::Escape => Some(F(Func::Ac)),
            gdk::Key::Left => Some(F(Func::Left)),
            gdk::Key::Right => Some(F(Func::Right)),
            gdk::Key::Up => Some(F(Func::Up)),
            gdk::Key::Down => Some(F(Func::Down)),
            gdk::Key::plus | gdk::Key::KP_Add => Some(T("+")),
            gdk::Key::minus | gdk::Key::KP_Subtract => Some(T("-")),
            gdk::Key::asterisk | gdk::Key::KP_Multiply => Some(T("×")),
            gdk::Key::slash | gdk::Key::KP_Divide => Some(P(TplKind::Frac)),
            gdk::Key::colon => Some(T("÷")),
            gdk::Key::asciicircum | gdk::Key::dead_circumflex => Some(P(TplKind::Pow)),
            gdk::Key::parenleft => Some(T("(")),
            gdk::Key::parenright => Some(T(")")),
            gdk::Key::period | gdk::Key::comma | gdk::Key::KP_Decimal | gdk::Key::KP_Separator => {
                Some(T("."))
            }
            gdk::Key::exclam => Some(T("!")),
            gdk::Key::percent => Some(T("%")),
            gdk::Key::p => Some(T("π")),
            gdk::Key::s => Some(T("sin(")),
            gdk::Key::c => Some(T("cos(")),
            gdk::Key::t => Some(T("tan(")),
            gdk::Key::l => Some(T("log(")),
            gdk::Key::n => Some(T("ln(")),
            gdk::Key::r => Some(P(TplKind::Sqrt)),
            gdk::Key::a => Some(T("Ans")),
            gdk::Key::e | gdk::Key::E => Some(T("E")),
            _ => {
                let digit = key.to_unicode().filter(|c| c.is_ascii_digit());
                digit.map(|d| {
                    const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
                    T(DIGITS[d as usize - '0' as usize])
                })
            }
        };
        match action {
            Some(a) => {
                self.do_action(a);
                glib::Propagation::Stop
            }
            None => glib::Propagation::Proceed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn total(p: PartHeights) -> i32 {
        p.display + p.ctrl + p.keys + 2 * GAP + 2 * MARGIN
    }

    #[test]
    fn parts_fill_the_height_without_gap() {
        for (w, h) in [(390, 1150), (390, 800), (560, 1000), (300, 700)] {
            let p = part_heights(w, h);
            assert!((total(p) - h).abs() <= 2, "{w}x{h}: {p:?}");
        }
    }

    #[test]
    fn display_stays_moderate() {
        let p = part_heights(390, 1150);
        assert!(p.display <= 1150 * 3 / 10, "{p:?}");
        assert!(p.display >= 110, "{p:?}");
    }

    #[test]
    fn number_keys_do_not_get_much_taller_than_wide() {
        let p = part_heights(390, 2000);
        let unit = p.ctrl as f64 / CTRL_UNITS;
        let num_row = unit * NUM_ROW_UNITS;
        let num_col = (390.0 - 16.0 - 20.0) / 5.0;
        assert!(num_row <= num_col * NUM_KEY_MAX_RATIO + 1.0, "{p:?}");
    }

    #[test]
    fn control_area_is_taller_than_a_key_row() {
        let p = part_heights(390, 1150);
        let unit = p.ctrl as f64 / CTRL_UNITS;
        assert!(p.ctrl as f64 > 2.0 * unit * NUM_ROW_UNITS, "{p:?}");
    }
}
