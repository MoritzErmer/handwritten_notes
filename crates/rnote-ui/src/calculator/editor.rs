//! Die Eingabe des Rechners als Baum, wie in einem Lehrbuch: ein Bruch hat Zähler und Nenner, eine
//! Wurzel ihren Radikanden, eine Potenz ihren Exponenten. Der Cursor steht in genau einer Folge
//! an einer Stelle; Pfeiltasten wandern hinein, hindurch und wieder hinaus, und ein Tippen mit Stift
//! oder Finger setzt ihn direkt in die angetippte Stelle (zum Beispiel in den Nenner).
//!
//! Gerechnet wird nicht auf dem Baum: [Editor::tokens] macht daraus die flache Folge, die der
//! Rechenkern liest (eine Vorlage wird zur Funktion mit Komma: „frac(“ Zähler „,“ Nenner „)“).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum TplKind {
    Frac,
    Mixed,
    Sqrt,
    Cbrt,
    Root,
    Pow,
    Exp10,
    ExpE,
    Abs,
    Logb,
}

impl TplKind {
    pub(crate) fn n_slots(self) -> usize {
        match self {
            TplKind::Frac | TplKind::Root | TplKind::Logb => 2,
            TplKind::Mixed => 3,
            _ => 1,
        }
    }

    fn open(self) -> &'static str {
        match self {
            TplKind::Frac => "frac(",
            TplKind::Mixed => "mixed(",
            TplKind::Sqrt => "√(",
            TplKind::Cbrt => "∛(",
            TplKind::Root => "root(",
            TplKind::Pow => "^(",
            TplKind::Exp10 => "10^(",
            TplKind::ExpE => "e^(",
            TplKind::Abs => "Abs(",
            TplKind::Logb => "logb(",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum Item {
    T(String),
    Tpl {
        kind: TplKind,
        slots: Vec<Vec<Item>>,
    },
}

impl Item {
    pub(crate) fn t(s: &str) -> Self {
        Item::T(s.to_string())
    }

    /// Zahlen, Konstanten und Variablen: was ein Bruch oder eine Wurzel beim Einfügen mitnimmt.
    fn is_simple(&self) -> bool {
        match self {
            Item::T(t) => is_simple_token(t),
            Item::Tpl { .. } => false,
        }
    }
}

pub(crate) fn is_simple_token(t: &str) -> bool {
    (t.len() == 1 && (t.as_bytes()[0].is_ascii_digit() || t == "."))
        || matches!(t, "π" | "e" | "Ans")
        || t.starts_with("var:")
}

/// Wo im Baum eine Folge liegt: für jede Ebene der Index der Vorlage in ihrer Folge und die Stelle.
pub(crate) type Path = Vec<(usize, usize)>;

#[derive(Debug, Clone, Default)]
pub(crate) struct Editor {
    pub(crate) root: Vec<Item>,
    pub(crate) path: Path,
    pub(crate) i: usize,
}

fn seq_at<'a>(root: &'a [Item], path: &[(usize, usize)]) -> Option<&'a Vec<Item>> {
    let (&(k, n), rest) = path.split_first()?;
    match root.get(k)? {
        Item::Tpl { slots, .. } => {
            let s = slots.get(n)?;
            if rest.is_empty() {
                Some(s)
            } else {
                seq_at(s, rest)
            }
        }
        Item::T(_) => None,
    }
}

fn seq_at_mut<'a>(root: &'a mut Vec<Item>, path: &[(usize, usize)]) -> Option<&'a mut Vec<Item>> {
    let Some((&(k, n), rest)) = path.split_first() else {
        return Some(root);
    };
    match root.get_mut(k)? {
        Item::Tpl { slots, .. } => seq_at_mut(slots.get_mut(n)?, rest),
        Item::T(_) => None,
    }
}

impl Editor {
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.root.is_empty()
    }

    pub(crate) fn seq(&self) -> &Vec<Item> {
        if self.path.is_empty() {
            &self.root
        } else {
            seq_at(&self.root, &self.path).expect("valid cursor path")
        }
    }

    fn seq_mut(&mut self) -> &mut Vec<Item> {
        seq_at_mut(&mut self.root, &self.path).expect("valid cursor path")
    }

    /// Die Vorlage, in der der Cursor steht: (Pfad ihrer Folge, ihr Index, Stelle, Art, Anzahl Stellen).
    fn parent(&self) -> Option<(Path, usize, usize, TplKind, usize)> {
        let (&(k, n), rest) = self.path.split_last()?;
        let seq = if rest.is_empty() {
            &self.root
        } else {
            seq_at(&self.root, rest)?
        };
        match seq.get(k)? {
            Item::Tpl { kind, slots } => Some((rest.to_vec(), k, n, *kind, slots.len())),
            Item::T(_) => None,
        }
    }

    /// Setzt den Cursor an eine Stelle, etwa nach einem Tippen in die Anzeige.
    pub(crate) fn set_cursor(&mut self, path: Path, i: usize) {
        if path.is_empty() || seq_at(&self.root, &path).is_some() {
            let len = if path.is_empty() {
                self.root.len()
            } else {
                seq_at(&self.root, &path).map(|s| s.len()).unwrap_or(0)
            };
            self.path = path;
            self.i = i.min(len);
        }
    }

    /// Ein einfaches Zeichen an der Schreibstelle.
    pub(crate) fn insert(&mut self, t: &str) {
        let i = self.i;
        self.seq_mut().insert(i, Item::t(t));
        self.i += 1;
    }

    /// Eine Vorlage. Ein Bruch oder eine n-te Wurzel nimmt die Zahl direkt vor der Schreibstelle
    /// mit (2, dann Bruch: 2 steht im Zähler) — so wie man es auf dem Papier meint.
    pub(crate) fn insert_tpl(&mut self, kind: TplKind) {
        let mut slots: Vec<Vec<Item>> = vec![Vec::new(); kind.n_slots()];
        let mut target = 0;
        if matches!(kind, TplKind::Frac | TplKind::Root) {
            let taken = self.take_operand();
            if !taken.is_empty() {
                slots[0] = taken;
                target = 1;
            }
        }
        let i = self.i;
        self.seq_mut().insert(i, Item::Tpl { kind, slots });
        self.path.push((i, target));
        self.i = seq_at(&self.root, &self.path).map(|s| s.len()).unwrap_or(0);
    }

    /// Die Zahl (oder Konstante, Variable) unmittelbar vor der Schreibstelle, herausgelöst.
    fn take_operand(&mut self) -> Vec<Item> {
        let end = self.i;
        let seq = self.seq();
        let mut j = end;
        while j > 0 && seq[j - 1].is_simple() {
            j -= 1;
        }
        let out: Vec<Item> = self.seq_mut().drain(j..end).collect();
        self.i = j;
        out
    }

    pub(crate) fn right(&mut self) {
        let len = self.seq().len();
        if self.i < len {
            if let Item::Tpl { .. } = &self.seq()[self.i] {
                self.path.push((self.i, 0));
                self.i = 0;
            } else {
                self.i += 1;
            }
            return;
        }
        let Some((ppath, k, n, _, n_slots)) = self.parent() else {
            // Am Ende rechts weiter: zurück an den Anfang.
            self.i = 0;
            return;
        };
        if n + 1 < n_slots {
            self.path.last_mut().unwrap().1 = n + 1;
            self.i = 0;
        } else {
            self.path = ppath;
            self.i = k + 1;
        }
    }

    pub(crate) fn left(&mut self) {
        if self.i > 0 {
            if let Item::Tpl { slots, .. } = &self.seq()[self.i - 1] {
                let last = slots.len() - 1;
                let len = slots[last].len();
                self.path.push((self.i - 1, last));
                self.i = len;
            } else {
                self.i -= 1;
            }
            return;
        }
        let Some((ppath, k, n, _, _)) = self.parent() else {
            self.i = self.root.len();
            return;
        };
        if n > 0 {
            self.path.last_mut().unwrap().1 = n - 1;
            self.i = self.seq().len();
        } else {
            self.path = ppath;
            self.i = k;
        }
    }

    /// Zwischen Zähler und Nenner wechseln. Gibt false zurück, wenn es nichts zu wechseln gab.
    pub(crate) fn vertical(&mut self, up: bool) -> bool {
        let mut level = self.path.len();
        while level > 0 {
            let (k, n) = self.path[level - 1];
            let outer = &self.path[..level - 1];
            let seq = if outer.is_empty() {
                &self.root
            } else {
                match seq_at(&self.root, outer) {
                    Some(s) => s,
                    None => return false,
                }
            };
            if let Some(Item::Tpl { kind, .. }) = seq.get(k)
                && matches!(kind, TplKind::Frac | TplKind::Mixed)
            {
                let top = if *kind == TplKind::Frac { 0 } else { 1 };
                let to = if up { top } else { top + 1 };
                if n == to || (*kind == TplKind::Mixed && n == 0) {
                    return false;
                }
                self.path.truncate(level);
                self.path[level - 1].1 = to;
                self.i = self.i.min(self.seq().len());
                return true;
            }
            level -= 1;
        }
        false
    }

    /// Löscht links vom Cursor. Eine Vorlage verschwindet erst, wenn sie leer ist.
    pub(crate) fn del(&mut self) {
        if self.i > 0 {
            let i = self.i;
            if let Item::Tpl { slots, .. } = &self.seq()[i - 1]
                && slots.iter().any(|s| !s.is_empty())
            {
                // Erst hinein und von hinten leeren — sonst wäre ein langer Bruch mit einem Druck weg.
                let last = slots.len() - 1;
                let len = slots[last].len();
                self.path.push((i - 1, last));
                self.i = len;
                if self.i == 0 {
                    self.del();
                }
                return;
            }
            self.seq_mut().remove(i - 1);
            self.i -= 1;
            return;
        }
        let Some((ppath, k, n, _, _)) = self.parent() else {
            return;
        };
        let parent_seq = seq_at_mut(&mut self.root, &ppath).expect("valid parent path");
        let Item::Tpl { slots, .. } = &parent_seq[k] else {
            return;
        };
        if slots.iter().all(|s| s.is_empty()) {
            // Leere Vorlage fällt weg.
            parent_seq.remove(k);
            self.path = ppath;
            self.i = k;
        } else if n > 0 {
            self.path.last_mut().unwrap().1 = n - 1;
            self.i = self.seq().len();
        } else {
            // Inhalt herausheben: die Vorlage löst sich auf, ihre Teile bleiben stehen.
            let content: Vec<Item> = slots.iter().flatten().cloned().collect();
            parent_seq.splice(k..=k, content);
            self.path = ppath;
            self.i = k;
        }
    }

    pub(crate) fn tokens(&self) -> Vec<String> {
        fn walk(s: &[Item], out: &mut Vec<String>) {
            for x in s {
                match x {
                    Item::T(t) => out.push(t.clone()),
                    Item::Tpl { kind, slots } => {
                        out.push(kind.open().to_string());
                        for (n, slot) in slots.iter().enumerate() {
                            if n > 0 {
                                out.push(",".to_string());
                            }
                            walk(slot, out);
                        }
                        out.push(")".to_string());
                    }
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out
    }

    pub(crate) fn load(&mut self, items: Vec<Item>) {
        self.i = items.len();
        self.root = items;
        self.path.clear();
    }
}

fn token_text(t: &str) -> String {
    match t {
        "neg" | "-" => "-".into(),
        "E" => "×10^".into(),
        "nCr" => " nCr ".into(),
        "nPr" => " nPr ".into(),
        "asin(" => "sin⁻¹(".into(),
        "acos(" => "cos⁻¹(".into(),
        "atan(" => "tan⁻¹(".into(),
        "asinh(" => "sinh⁻¹(".into(),
        "acosh(" => "cosh⁻¹(".into(),
        "atanh(" => "tanh⁻¹(".into(),
        _ => t.strip_prefix("var:").unwrap_or(t).to_string(),
    }
}

/// Die Eingabe als Zeile zum Kopieren: 1/8+1/4, √(50), 2^10, (27)^(1/3).
pub(crate) fn items_to_text(items: &[Item]) -> String {
    fn seq(s: &[Item]) -> String {
        s.iter().map(one).collect()
    }
    fn group(s: &[Item]) -> String {
        if !s.is_empty() && s.iter().all(|x| x.is_simple()) {
            seq(s)
        } else {
            format!("({})", seq(s))
        }
    }
    fn one(x: &Item) -> String {
        match x {
            Item::T(t) => token_text(t),
            Item::Tpl { kind, slots } => {
                let a = &slots[0];
                match kind {
                    TplKind::Frac => format!("{}/{}", group(a), group(&slots[1])),
                    TplKind::Mixed => {
                        format!("({}+{}/{})", seq(a), group(&slots[1]), group(&slots[2]))
                    }
                    TplKind::Sqrt => format!("√({})", seq(a)),
                    TplKind::Cbrt => format!("∛({})", seq(a)),
                    TplKind::Root => format!("{}^(1/{})", group(&slots[1]), group(a)),
                    TplKind::Pow => format!("^{}", group(a)),
                    TplKind::Exp10 => format!("10^{}", group(a)),
                    TplKind::ExpE => format!("e^{}", group(a)),
                    TplKind::Abs => format!("|{}|", seq(a)),
                    TplKind::Logb => format!("log_{}({})", group(a), seq(&slots[1])),
                }
            }
        }
    }
    seq(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(ed: &mut Editor, s: &str) {
        for c in s.chars() {
            ed.insert(&c.to_string());
        }
    }

    #[test]
    fn fraction_takes_operand_and_navigates() {
        let mut ed = Editor::default();
        typed(&mut ed, "12");
        ed.insert_tpl(TplKind::Frac);
        // Der Cursor steht im Nenner, die 12 im Zähler.
        assert_eq!(ed.path, vec![(0, 1)]);
        typed(&mut ed, "5");
        assert_eq!(ed.tokens().join(""), "frac(12,5)");
        assert!(ed.vertical(true));
        assert_eq!(ed.path, vec![(0, 0)]);
        ed.right();
        ed.right();
        ed.right();
        assert_eq!(ed.path, vec![(0, 1)]);
        ed.right();
        assert!(ed.path.is_empty());
        assert_eq!(ed.i, 1);
    }

    #[test]
    fn tap_sets_cursor_in_denominator() {
        let mut ed = Editor::default();
        ed.insert_tpl(TplKind::Frac);
        typed(&mut ed, "3");
        ed.set_cursor(vec![], 1);
        ed.set_cursor(vec![(0, 1)], 0);
        typed(&mut ed, "4");
        assert_eq!(ed.tokens().join(""), "frac(3,4)");
        assert_eq!(items_to_text(&ed.root), "3/4");
    }

    #[test]
    fn delete_unwraps_templates() {
        let mut ed = Editor::default();
        typed(&mut ed, "2");
        ed.insert_tpl(TplKind::Sqrt);
        typed(&mut ed, "9");
        ed.right();
        assert_eq!(ed.tokens().join(""), "2√(9)");
        ed.del();
        ed.del();
        ed.del();
        assert_eq!(ed.tokens().join(""), "2");
    }
}
