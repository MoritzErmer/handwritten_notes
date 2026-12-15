//! Die Anzeige des Rechners: die Eingabe in Lehrbuch-Darstellung (Brüche übereinander, Wurzeln mit
//! Wurzelzeichen, Exponenten hochgestellt) und darunter das Ergebnis.
//!
//! Die Anzeige merkt sich beim Zeichnen, wo jede Folge (Zähler, Nenner, Radikand, …) und jede
//! Schreibstelle darin liegt. Ein Tippen mit Stift, Finger oder Maus setzt den Cursor so direkt an
//! die angetippte Stelle, auch in eine leere Vorlage.

use super::editor::{Item, Path, TplKind};
use super::engine::Shown;
use gtk4::{
    GestureClick, Widget, gdk, glib, graphene, gsk, pango, prelude::*, subclass::prelude::*,
};
use std::cell::RefCell;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Normal,
    Operator,
    Variable,
    Function,
    Placeholder,
    Caret,
    Error,
    Dim,
}

#[derive(Debug, Clone)]
enum Op {
    /// Text mit seiner linken oberen Ecke.
    Text {
        x: f64,
        y: f64,
        layout: pango::Layout,
        role: Role,
    },
    Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        role: Role,
    },
    Line {
        points: Vec<(f64, f64)>,
        width: f64,
        role: Role,
    },
    EmptySlot {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
}

impl Op {
    fn translate(&mut self, dx: f64, dy: f64) {
        match self {
            Op::Text { x, y, .. } | Op::Rect { x, y, .. } | Op::EmptySlot { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            Op::Line { points, .. } => {
                for p in points {
                    p.0 += dx;
                    p.1 += dy;
                }
            }
        }
    }
}

/// Wo eine Folge liegt, und die x-Position jeder Schreibstelle darin.
#[derive(Debug, Clone)]
pub(crate) struct SlotHit {
    path: Path,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    xs: Vec<f64>,
}

/// Ein gesetzter Ausdruck. Die y-Koordinaten zählen von der Grundlinie aus (nach unten positiv).
#[derive(Debug, Clone, Default)]
struct LBox {
    w: f64,
    asc: f64,
    desc: f64,
    ops: Vec<Op>,
    slots: Vec<SlotHit>,
}

impl LBox {
    fn place(&mut self, mut other: LBox, dx: f64, dy: f64) {
        for mut op in other.ops.drain(..) {
            op.translate(dx, dy);
            self.ops.push(op);
        }
        for mut s in other.slots.drain(..) {
            s.x += dx;
            s.y += dy;
            for x in &mut s.xs {
                *x += dx;
            }
            self.slots.push(s);
        }
        self.asc = self.asc.max(other.asc - dy);
        self.desc = self.desc.max(other.desc + dy);
    }
}

struct Typesetter<'a> {
    widget: &'a Widget,
    family: String,
    /// Grundgröße in Pixeln; tiefer verschachtelte Teile werden kleiner, aber nicht kleiner als min.
    min: f64,
    cursor: Option<(&'a Path, usize)>,
    /// Ob Schreibstellen für das Antippen gemerkt werden.
    record: bool,
}

impl Typesetter<'_> {
    fn text(&self, s: &str, size: f64, role: Role) -> LBox {
        let layout = self.widget.create_pango_layout(Some(s));
        let mut font = pango::FontDescription::new();
        font.set_family(&self.family);
        font.set_absolute_size(size * pango::SCALE as f64);
        if matches!(role, Role::Function) {
            font.set_weight(pango::Weight::Normal);
        }
        if matches!(role, Role::Variable) {
            font.set_style(pango::Style::Italic);
        }
        layout.set_font_description(Some(&font));
        let (_, logical) = layout.pixel_extents();
        let baseline = layout.baseline() as f64 / pango::SCALE as f64;
        LBox {
            w: logical.width() as f64,
            asc: baseline,
            desc: logical.height() as f64 - baseline,
            ops: vec![Op::Text {
                x: 0.0,
                y: -baseline,
                layout,
                role,
            }],
            slots: vec![],
        }
    }

    fn smaller(&self, size: f64, f: f64) -> f64 {
        (size * f).max(self.min)
    }

    fn token(&self, t: &str, size: f64) -> LBox {
        let (s, role): (String, Role) = match t {
            "+" => ("\u{2009}+\u{2009}".into(), Role::Operator),
            "-" => ("\u{2009}−\u{2009}".into(), Role::Operator),
            "×" => ("\u{2009}×\u{2009}".into(), Role::Operator),
            "÷" => ("\u{2009}÷\u{2009}".into(), Role::Operator),
            "neg" => ("−".into(), Role::Normal),
            "nCr" => ("\u{2009}C\u{2009}".into(), Role::Operator),
            "nPr" => ("\u{2009}P\u{2009}".into(), Role::Operator),
            "π" | "e" => (t.into(), Role::Variable),
            "asin(" => ("sin⁻¹(".into(), Role::Function),
            "acos(" => ("cos⁻¹(".into(), Role::Function),
            "atan(" => ("tan⁻¹(".into(), Role::Function),
            "asinh(" => ("sinh⁻¹(".into(), Role::Function),
            "acosh(" => ("cosh⁻¹(".into(), Role::Function),
            "atanh(" => ("tanh⁻¹(".into(), Role::Function),
            "Ans" | "Ran#" => (t.into(), Role::Function),
            _ if t.ends_with('(') && t.len() > 1 => (t.into(), Role::Function),
            _ if t.starts_with("var:") => (t[4..].into(), Role::Variable),
            _ => (t.into(), Role::Normal),
        };
        self.text(&s, size, role)
    }

    fn sup(&self, mut b: LBox, size: f64) -> (LBox, f64) {
        let raise = size * 0.42;
        let mut out = LBox::default();
        let w = b.w;
        let ops = std::mem::take(&mut b.ops);
        let slots = std::mem::take(&mut b.slots);
        out.place(
            LBox {
                w,
                asc: b.asc,
                desc: b.desc,
                ops,
                slots,
            },
            0.0,
            -raise,
        );
        out.w = w;
        (out, raise)
    }

    fn seq(&self, items: &[Item], path: &Path, size: f64, is_slot: bool) -> LBox {
        let mut out = LBox {
            asc: size * 0.78,
            desc: size * 0.22,
            ..Default::default()
        };
        let mut xs = Vec::with_capacity(items.len() + 1);
        let mut x = 0.0;
        // Nach „×10“ stehen die Ziffern des Exponenten hochgestellt.
        let mut in_exp = false;
        for (k, item) in items.iter().enumerate() {
            xs.push(x);
            let b = match item {
                Item::T(t) => {
                    let exp_digit = in_exp
                        && (t == "neg"
                            || t == "-"
                            || (t.len() == 1 && t.as_bytes()[0].is_ascii_digit()));
                    if exp_digit {
                        let small = self.smaller(size, 0.68);
                        let txt = if t == "neg" || t == "-" {
                            "−"
                        } else {
                            t.as_str()
                        };
                        self.sup(self.text(txt, small, Role::Normal), size).0
                    } else {
                        in_exp = false;
                        match t.as_str() {
                            "E" => {
                                in_exp = true;
                                self.text("×10", size, Role::Operator)
                            }
                            "²" | "³" | "⁻¹" => {
                                let s = match t.as_str() {
                                    "²" => "2",
                                    "³" => "3",
                                    _ => "−1",
                                };
                                self.sup(self.text(s, self.smaller(size, 0.68), Role::Normal), size)
                                    .0
                            }
                            _ => self.token(t, size),
                        }
                    }
                }
                Item::Tpl { kind, slots } => {
                    in_exp = false;
                    let mut p = path.clone();
                    p.push((k, 0));
                    self.tpl(*kind, slots, p, size)
                }
            };
            let w = b.w;
            out.place(b, x, 0.0);
            x += w;
        }
        xs.push(x);
        if is_slot && items.is_empty() {
            // Leere Stelle: ein gestricheltes Kästchen, groß genug zum Antippen.
            let (w, h) = (size * 0.62, size * 0.82);
            out.ops.push(Op::EmptySlot {
                x: size * 0.06,
                y: -h + size * 0.12,
                w,
                h,
            });
            x = size * 0.74;
            xs = vec![size * 0.06 + w * 0.5];
        }
        out.w = x;
        if let Some((cpath, ci)) = self.cursor
            && cpath == path
            && let Some(&cx) = xs.get(ci)
        {
            let cx = if items.is_empty() && is_slot {
                size * 0.06 + size * 0.31
            } else {
                cx
            };
            out.ops.push(Op::Rect {
                x: cx - 1.0,
                y: -size * 0.85,
                w: 2.0,
                h: size * 1.05,
                role: Role::Caret,
            });
        }
        if self.record {
            let (asc, desc) = (out.asc, out.desc);
            out.slots.push(SlotHit {
                path: path.clone(),
                x: 0.0,
                y: -asc,
                w: out.w.max(size * 0.5),
                h: asc + desc,
                xs,
            });
        }
        out
    }

    fn slot(&self, slots: &[Vec<Item>], path: &Path, n: usize, size: f64) -> LBox {
        let mut p = path.clone();
        p.last_mut().unwrap().1 = n;
        self.seq(&slots[n], &p, size, true)
    }

    fn frac(&self, num: LBox, den: LBox, size: f64) -> LBox {
        let pad = size * 0.14;
        let w = num.w.max(den.w) + 2.0 * pad;
        let axis = size * 0.3;
        let t = (size * 0.06).max(1.2);
        let gap = size * 0.1;
        let mut out = LBox {
            w,
            ..Default::default()
        };
        let num_base = -axis - t / 2.0 - gap - num.desc;
        let den_base = -axis + t / 2.0 + gap + den.asc;
        let (nw, dw) = (num.w, den.w);
        out.place(num, (w - nw) / 2.0, num_base);
        out.place(den, (w - dw) / 2.0, den_base);
        out.ops.push(Op::Rect {
            x: pad * 0.5,
            y: -axis - t / 2.0,
            w: w - pad,
            h: t,
            role: Role::Normal,
        });
        out.w = w;
        out
    }

    fn radical(&self, inner: LBox, index: Option<LBox>, size: f64) -> LBox {
        let gap = size * 0.1;
        let lw = (size * 0.06).max(1.2);
        let top = -inner.asc - gap - lw;
        let idx_w = index.as_ref().map(|i| i.w).unwrap_or(0.0);
        let shift = (idx_w - size * 0.22).max(0.0);
        let rw = size * 0.55;
        let mut out = LBox::default();
        if let Some(idx) = index {
            let idx_base = -size * 0.42;
            let w = idx.w;
            out.place(idx, shift + size * 0.24 - w, idx_base);
        }
        let x0 = shift;
        let inner_w = inner.w;
        let inner_desc = inner.desc;
        out.place(inner, x0 + rw + size * 0.04, 0.0);
        out.ops.push(Op::Line {
            points: vec![
                (x0, -size * 0.32),
                (x0 + size * 0.12, -size * 0.38),
                (x0 + size * 0.28, inner_desc),
                (x0 + rw, top),
                (x0 + rw + inner_w + size * 0.12, top),
            ],
            width: lw,
            role: Role::Normal,
        });
        out.asc = out.asc.max(-top + lw);
        out.w = x0 + rw + inner_w + size * 0.16;
        out
    }

    fn tpl(&self, kind: TplKind, slots: &[Vec<Item>], path: Path, size: f64) -> LBox {
        match kind {
            TplKind::Frac => {
                let s = self.smaller(size, 0.9);
                let num = self.slot(slots, &path, 0, s);
                let den = self.slot(slots, &path, 1, s);
                self.frac(num, den, size)
            }
            TplKind::Mixed => {
                let whole = self.slot(slots, &path, 0, size);
                let s = self.smaller(size, 0.9);
                let f = self.frac(
                    self.slot(slots, &path, 1, s),
                    self.slot(slots, &path, 2, s),
                    size,
                );
                let mut out = LBox::default();
                let ww = whole.w;
                let fw = f.w;
                out.place(whole, 0.0, 0.0);
                out.place(f, ww, 0.0);
                out.w = ww + fw;
                out
            }
            TplKind::Sqrt => self.radical(self.slot(slots, &path, 0, size), None, size),
            TplKind::Cbrt => {
                let idx = self.text("3", self.smaller(size, 0.55), Role::Normal);
                self.radical(self.slot(slots, &path, 0, size), Some(idx), size)
            }
            TplKind::Root => {
                let idx = self.slot(slots, &path, 0, self.smaller(size, 0.55));
                self.radical(self.slot(slots, &path, 1, size), Some(idx), size)
            }
            TplKind::Pow => {
                let s = self.slot(slots, &path, 0, self.smaller(size, 0.68));
                self.sup(s, size).0
            }
            TplKind::Exp10 | TplKind::ExpE => {
                let base = if kind == TplKind::Exp10 {
                    self.text("10", size, Role::Normal)
                } else {
                    self.text("e", size, Role::Variable)
                };
                let (sup, _) = self.sup(self.slot(slots, &path, 0, self.smaller(size, 0.68)), size);
                let mut out = LBox::default();
                let bw = base.w;
                let sw = sup.w;
                out.place(base, 0.0, 0.0);
                out.place(sup, bw, 0.0);
                out.w = bw + sw;
                out
            }
            TplKind::Abs => {
                let inner = self.slot(slots, &path, 0, size);
                let lw = (size * 0.06).max(1.2);
                let pad = size * 0.14;
                let (asc, desc, iw) = (inner.asc, inner.desc, inner.w);
                let mut out = LBox::default();
                out.place(inner, pad + lw, 0.0);
                for x in [pad * 0.5, pad * 1.5 + lw + iw] {
                    out.ops.push(Op::Rect {
                        x,
                        y: -asc,
                        w: lw,
                        h: asc + desc,
                        role: Role::Normal,
                    });
                }
                out.w = 2.0 * pad + 2.0 * lw + iw;
                out
            }
            TplKind::Logb => {
                let log = self.text("log", size, Role::Function);
                let base = self.slot(slots, &path, 0, self.smaller(size, 0.62));
                let open = self.text("(", size, Role::Function);
                let arg = self.slot(slots, &path, 1, size);
                let close = self.text(")", size, Role::Function);
                let mut out = LBox::default();
                let mut x = 0.0;
                for (b, dy) in [
                    (log, 0.0),
                    (base, size * 0.28),
                    (open, 0.0),
                    (arg, 0.0),
                    (close, 0.0),
                ] {
                    let w = b.w;
                    out.place(b, x, dy);
                    x += w;
                }
                out.w = x;
                out
            }
        }
    }
}

/// Ein Ergebnis als Folge von Vorlagen, damit es genauso gesetzt wird wie die Eingabe.
pub(crate) fn shown_items(s: &Shown) -> Vec<Item> {
    fn digits(s: &str) -> Vec<Item> {
        s.chars()
            .map(|c| match c {
                '-' => Item::t("neg"),
                c => Item::T(c.to_string()),
            })
            .collect()
    }
    let mut out = Vec::new();
    match s {
        Shown::Dec(t) => out = digits(t),
        Shown::Sci { mant, exp } => {
            out = digits(mant);
            out.push(Item::t("E"));
            out.extend(digits(&exp.to_string()));
        }
        Shown::Frac {
            neg,
            whole,
            num,
            den,
        } => {
            if *neg {
                out.push(Item::t("neg"));
            }
            out.push(match whole {
                Some(w) => Item::Tpl {
                    kind: TplKind::Mixed,
                    slots: vec![digits(w), digits(num), digits(den)],
                },
                None => Item::Tpl {
                    kind: TplKind::Frac,
                    slots: vec![digits(num), digits(den)],
                },
            });
        }
        Shown::Surd { neg, a, b, c } => {
            if *neg {
                out.push(Item::t("neg"));
            }
            let mut top = digits(a);
            top.push(Item::Tpl {
                kind: TplKind::Sqrt,
                slots: vec![digits(b)],
            });
            if c.is_empty() {
                out.extend(top);
            } else {
                out.push(Item::Tpl {
                    kind: TplKind::Frac,
                    slots: vec![top, digits(c)],
                });
            }
        }
        Shown::Pi { neg, a, c } => {
            if *neg {
                out.push(Item::t("neg"));
            }
            let mut top = digits(a);
            top.push(Item::t("π"));
            if c.is_empty() {
                out.extend(top);
            } else {
                out.push(Item::Tpl {
                    kind: TplKind::Frac,
                    slots: vec![top, digits(c)],
                });
            }
        }
    }
    out
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DisplayContent {
    pub(crate) input: Vec<Item>,
    /// Cursor in der Eingabe; None, solange ein Ergebnis gezeigt wird.
    pub(crate) cursor: Option<(Path, usize)>,
    pub(crate) result: Option<Vec<Item>>,
    pub(crate) error: Option<String>,
    /// Kleine Statusanzeige oben (SHIFT, ALPHA, Winkelmaß, …).
    pub(crate) status: String,
}

type TapCallback = Box<dyn Fn(Option<(Path, usize)>, bool)>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct RnCalcDisplay {
        pub(super) content: RefCell<DisplayContent>,
        pub(super) hits: RefCell<Vec<SlotHit>>,
        pub(super) input_rect: RefCell<(f64, f64)>,
        pub(super) scroll: RefCell<f64>,
        pub(super) on_tap: RefCell<Option<TapCallback>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnCalcDisplay {
        const NAME: &'static str = "RnCalcDisplay";
        type Type = super::RnCalcDisplay;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("calcdisplay");
        }
    }

    impl ObjectImpl for RnCalcDisplay {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_focusable(true);
            obj.set_cursor_from_name(Some("text"));

            // Alle Eingabegeräte: Maus, Stift und Finger.
            let tap = GestureClick::builder().button(0).build();
            tap.connect_released(glib::clone!(
                #[weak]
                obj,
                move |g, _n, x, y| {
                    g.set_state(gtk4::EventSequenceState::Claimed);
                    obj.grab_focus();
                    obj.handle_tap(x, y);
                }
            ));
            obj.add_controller(tap);
        }
    }

    impl WidgetImpl for RnCalcDisplay {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk4::Orientation::Horizontal => (120, 300, -1, -1),
                _ => {
                    let w = if for_size > 0 { for_size as f64 } else { 300.0 };
                    let h = (w * 0.48).clamp(110.0, 260.0) as i32;
                    (110, h, -1, -1)
                }
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            self.obj().draw(snapshot);
        }
    }
}

glib::wrapper! {
    pub(crate) struct RnCalcDisplay(ObjectSubclass<imp::RnCalcDisplay>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnCalcDisplay {
    fn default() -> Self {
        glib::Object::new()
    }
}

fn base_size(width: f64) -> f64 {
    (width / 12.5).clamp(17.0, 34.0)
}

impl RnCalcDisplay {
    pub(crate) fn set_content(&self, content: DisplayContent) {
        *self.imp().content.borrow_mut() = content;
        self.queue_draw();
    }

    /// Aufgerufen nach einem Tippen: mit der Schreibstelle, wenn in die Eingabe getippt wurde, und
    /// `true`, wenn auf das Ergebnis getippt wurde.
    pub(crate) fn connect_tap<F: Fn(Option<(Path, usize)>, bool) + 'static>(&self, f: F) {
        *self.imp().on_tap.borrow_mut() = Some(Box::new(f));
    }

    fn family(&self) -> String {
        self.pango_context()
            .font_description()
            .and_then(|f| f.family().map(|f| f.to_string()))
            .unwrap_or_else(|| "Sans".to_string())
    }

    fn handle_tap(&self, x: f64, y: f64) {
        let imp = self.imp();
        let (input_top, input_bottom) = *imp.input_rect.borrow();
        let on_tap = imp.on_tap.borrow();
        let Some(cb) = on_tap.as_ref() else { return };
        if y > input_bottom + 4.0 {
            cb(None, true);
            return;
        }
        // Die tiefste Folge, deren (großzügig erweiterter) Bereich den Punkt enthält.
        let margin = 8.0;
        let hits = imp.hits.borrow();
        let best = hits
            .iter()
            .filter(|h| {
                x >= h.x - margin
                    && x <= h.x + h.w + margin
                    && y >= h.y - margin
                    && y <= h.y + h.h + margin
            })
            .min_by(|a, b| {
                // Zuerst die tiefere Verschachtelung, dann die kleinere Fläche, dann die nähere.
                b.path
                    .len()
                    .cmp(&a.path.len())
                    .then((a.w * a.h).total_cmp(&(b.w * b.h)))
            })
            .or_else(|| {
                if y >= input_top - margin {
                    hits.iter().find(|h| h.path.is_empty())
                } else {
                    None
                }
            });
        if let Some(h) = best {
            let i =
                h.xs.iter()
                    .enumerate()
                    .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
                    .map(|(i, _)| i)
                    .unwrap_or(0);
            cb(Some((h.path.clone(), i)), false);
        } else {
            cb(None, false);
        }
    }

    fn role_color(&self, role: Role) -> gdk::RGBA {
        let fg = WidgetExt::color(self);
        let accent = adw::StyleManager::default().accent_color_rgba();
        match role {
            Role::Normal | Role::Variable => fg,
            Role::Operator => accent,
            Role::Function => fg.with_alpha(fg.alpha() * 0.85),
            Role::Placeholder | Role::Dim => fg.with_alpha(fg.alpha() * 0.45),
            Role::Caret => accent,
            Role::Error => gdk::RGBA::new(0.88, 0.11, 0.14, 1.0),
        }
    }

    fn draw_ops(&self, snapshot: &gtk4::Snapshot, ops: &[Op]) {
        for op in ops {
            match op {
                Op::Text { x, y, layout, role } => {
                    snapshot.save();
                    snapshot.translate(&graphene::Point::new(*x as f32, *y as f32));
                    snapshot.append_layout(layout, &self.role_color(*role));
                    snapshot.restore();
                }
                Op::Rect { x, y, w, h, role } => {
                    snapshot.append_color(
                        &self.role_color(*role),
                        &graphene::Rect::new(*x as f32, *y as f32, *w as f32, *h as f32),
                    );
                }
                Op::Line {
                    points,
                    width,
                    role,
                } => {
                    let pb = gsk::PathBuilder::new();
                    for (k, p) in points.iter().enumerate() {
                        if k == 0 {
                            pb.move_to(p.0 as f32, p.1 as f32);
                        } else {
                            pb.line_to(p.0 as f32, p.1 as f32);
                        }
                    }
                    let stroke = gsk::Stroke::new(*width as f32);
                    stroke.set_line_join(gsk::LineJoin::Round);
                    stroke.set_line_cap(gsk::LineCap::Round);
                    snapshot.append_stroke(&pb.to_path(), &stroke, &self.role_color(*role));
                }
                Op::EmptySlot { x, y, w, h } => {
                    let pb = gsk::PathBuilder::new();
                    pb.add_rounded_rect(&gsk::RoundedRect::from_rect(
                        graphene::Rect::new(*x as f32, *y as f32, *w as f32, *h as f32),
                        3.0,
                    ));
                    let stroke = gsk::Stroke::new(1.3);
                    stroke.set_dash(&[3.0, 2.5]);
                    let path = pb.to_path();
                    snapshot.append_fill(
                        &path,
                        gsk::FillRule::Winding,
                        &self.role_color(Role::Placeholder).with_alpha(0.12),
                    );
                    snapshot.append_stroke(&path, &stroke, &self.role_color(Role::Placeholder));
                }
            }
        }
    }

    fn draw(&self, snapshot: &gtk4::Snapshot) {
        let imp = self.imp();
        let content = imp.content.borrow();
        let (w, h) = (self.width() as f64, self.height() as f64);
        let base = base_size(w);
        let pad = (base * 0.55).round();
        let family = self.family();

        // Statuszeile
        let small = Typesetter {
            widget: self.upcast_ref(),
            family: family.clone(),
            min: 9.0,
            cursor: None,
            record: false,
        };
        let status_h = (base * 0.55).max(11.0);
        if !content.status.is_empty() {
            let mut st = small.text(&content.status, status_h * 0.9, Role::Dim);
            let sw = st.w;
            for op in &mut st.ops {
                op.translate(w - pad - sw, pad * 0.5 + st.asc);
            }
            self.draw_ops(snapshot, &st.ops);
        }

        // Eingabe
        let ts = Typesetter {
            widget: self.upcast_ref(),
            family: family.clone(),
            min: (base * 0.5).max(10.0),
            cursor: content.cursor.as_ref().map(|(p, i)| (p, *i)),
            record: true,
        };
        let root_path: Path = Vec::new();
        let mut input = ts.seq(&content.input, &root_path, base, false);
        let top = pad * 0.5 + status_h + 2.0;
        let input_y = top + input.asc;
        // Waagerecht verschieben, damit der Cursor sichtbar bleibt.
        let view_w = w - 2.0 * pad;
        let mut scroll = *imp.scroll.borrow();
        if input.w <= view_w {
            scroll = 0.0;
        } else if let Some((cpath, ci)) = &content.cursor {
            let cx = input
                .slots
                .iter()
                .find(|s| &s.path == cpath)
                .and_then(|s| s.xs.get(*ci).copied())
                .unwrap_or(input.w);
            if cx + scroll > view_w - base {
                scroll = view_w - base - cx;
            }
            if cx + scroll < base {
                scroll = base - cx;
            }
            scroll = scroll.clamp(view_w - input.w - base * 0.3, 0.0);
        }
        *imp.scroll.borrow_mut() = scroll;
        let dx = pad + scroll;
        for op in &mut input.ops {
            op.translate(dx, input_y);
        }
        let mut hits = std::mem::take(&mut input.slots);
        for s in &mut hits {
            s.x += dx;
            s.y += input_y;
            for x in &mut s.xs {
                *x += dx;
            }
        }
        *imp.input_rect.borrow_mut() = (top, input_y + input.desc);
        *imp.hits.borrow_mut() = hits;

        snapshot.push_clip(&graphene::Rect::new(
            pad as f32 * 0.5,
            0.0,
            (w - pad) as f32,
            h as f32,
        ));
        self.draw_ops(snapshot, &input.ops);
        snapshot.pop();

        // Ergebnis, rechtsbündig und größer; zu breite Ergebnisse werden kleiner gesetzt.
        // Platz unter der Eingabe; ein hohes Ergebnis (Bruch) wird kleiner gesetzt, bis es passt.
        let result_space = h - (input_y + input.desc) - pad * 0.6;
        let result_ops = if let Some(err) = &content.error {
            let r = small.text(err, base, Role::Error);
            Some(r)
        } else if let Some(items) = &content.result {
            let mut size = base * 1.3;
            let mut r;
            loop {
                let rs = Typesetter {
                    widget: self.upcast_ref(),
                    family: family.clone(),
                    min: (size * 0.5).max(10.0),
                    cursor: None,
                    record: false,
                };
                r = rs.seq(items, &root_path, size, false);
                let fits_h = r.asc + r.desc <= result_space;
                if (r.w <= view_w && fits_h) || size < base * 0.45 {
                    break;
                }
                size *= 0.85;
            }
            Some(r)
        } else {
            None
        };
        if let Some(mut r) = result_ops {
            let rw = r.w;
            let ry = h - pad * 0.6 - r.desc;
            for op in &mut r.ops {
                op.translate(w - pad - rw, ry);
            }
            self.draw_ops(snapshot, &r.ops);
        }
    }
}
