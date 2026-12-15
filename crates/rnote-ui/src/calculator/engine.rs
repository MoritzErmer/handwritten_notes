//! Rechenkern des Rechners, nach dem Funktionsumfang eines Schul-Taschenrechners:
//! exakte Brüche, Wurzeln und Vielfache von π, Winkel in Grad, Bogenmaß und Neugrad,
//! Kombinatorik, Variablen und ein Speicher.
//!
//! Gerechnet wird mit zwei Darstellungen zugleich: einer Gleitkommazahl und, solange es geht,
//! einem exakten Bruch. So ergibt 1/3 + 1/6 genau 1/2 und nicht 0,4999…
//! Wird ein Bruch zu groß für 128 Bit, wird nur noch mit der Gleitkommazahl weitergerechnet.
//!
//! Die Eingabe ist eine Liste von Tokens, wie sie der Editor aus seinen Vorlagen erzeugt:
//! Ziffern einzeln, Funktionen mit ihrer öffnenden Klammer („sin(“), Vorlagen als Funktionen mit
//! Komma („frac(“ a „,“ b „)“). Fehlende schließende Klammern am Ende gelten als gesetzt.

use serde::{Deserialize, Serialize};
use std::f64::consts::{E, PI};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Angle {
    Deg,
    Rad,
    Gra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Format {
    Norm1,
    Norm2,
    Fix,
    Sci,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct CalcMode {
    pub(crate) angle: Angle,
    pub(crate) format: Format,
    /// Nachkommastellen bei „fix“, gültige Stellen bei „sci“.
    pub(crate) digits: u32,
    /// Exakte Ausgabe (Brüche, Wurzeln, π) statt nur Dezimalzahlen.
    pub(crate) math: bool,
    /// Unechte Brüche als gemischte Zahl („1 1/2“).
    pub(crate) mixed: bool,
}

impl Default for CalcMode {
    fn default() -> Self {
        Self {
            angle: Angle::Deg,
            format: Format::Norm1,
            digits: 4,
            math: true,
            mixed: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CalcError {
    Syntax,
    Math,
    Stack,
}

pub(crate) type CResult<T> = Result<T, CalcError>;

// ————————————————————————————————————————— Exakte Brüche

/// Größter Betrag für Zähler und Nenner, damit Produkte zweier Brüche nicht überlaufen.
const LIMIT: i128 = 10_i128.pow(30);

fn gcd(mut a: i128, mut b: i128) -> i128 {
    a = a.abs();
    b = b.abs();
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Rat {
    pub(crate) n: i128,
    pub(crate) d: i128,
}

impl Rat {
    /// Ein gekürzter Bruch, oder None bei Nenner null oder wenn er zu groß wird.
    pub(crate) fn new(n: i128, d: i128) -> Option<Self> {
        if d == 0 {
            return None;
        }
        let (mut n, mut d) = if d < 0 {
            (n.checked_neg()?, d.checked_neg()?)
        } else {
            (n, d)
        };
        let g = gcd(n, d).max(1);
        n /= g;
        d /= g;
        if n.abs() > LIMIT || d > LIMIT {
            return None;
        }
        Some(Self { n, d })
    }

    pub(crate) fn int(n: i128) -> Self {
        Self { n, d: 1 }
    }

    pub(crate) fn value(&self) -> f64 {
        self.n as f64 / self.d as f64
    }

    pub(crate) fn is_int(&self) -> bool {
        self.d == 1
    }

    fn add(&self, o: &Rat) -> Option<Rat> {
        Rat::new(
            self.n
                .checked_mul(o.d)?
                .checked_add(o.n.checked_mul(self.d)?)?,
            self.d.checked_mul(o.d)?,
        )
    }

    fn sub(&self, o: &Rat) -> Option<Rat> {
        self.add(&o.neg())
    }

    fn mul(&self, o: &Rat) -> Option<Rat> {
        // Über Kreuz kürzen, damit die Produkte klein bleiben.
        let g1 = gcd(self.n, o.d).max(1);
        let g2 = gcd(o.n, self.d).max(1);
        Rat::new(
            (self.n / g1).checked_mul(o.n / g2)?,
            (self.d / g2).checked_mul(o.d / g1)?,
        )
    }

    fn div(&self, o: &Rat) -> Option<Rat> {
        if o.n == 0 {
            return None;
        }
        self.mul(&Rat { n: o.d, d: o.n }.normalized()?)
    }

    fn normalized(self) -> Option<Rat> {
        Rat::new(self.n, self.d)
    }

    fn neg(&self) -> Rat {
        Rat {
            n: -self.n,
            d: self.d,
        }
    }
}

/// Ganzzahlige Quadratwurzel, oder None, wenn es keine glatte gibt.
fn isqrt(v: i128) -> Option<i128> {
    if v < 0 {
        return None;
    }
    if v < 2 {
        return Some(v);
    }
    let mut x = (v as f64).sqrt() as i128;
    while x.checked_mul(x).is_none_or(|s| s > v) {
        x -= 1;
    }
    while (x + 1).checked_mul(x + 1).is_some_and(|s| s <= v) {
        x += 1;
    }
    (x * x == v).then_some(x)
}

fn icbrt(v: i128) -> Option<i128> {
    let neg = v < 0;
    let a = v.abs();
    let mut x = (a as f64).cbrt().round() as i128;
    let cube = |x: i128| x.checked_mul(x).and_then(|s| s.checked_mul(x));
    while cube(x).is_none_or(|c| c > a) {
        x -= 1;
    }
    while cube(x + 1).is_some_and(|c| c <= a) {
        x += 1;
    }
    (cube(x) == Some(a)).then_some(if neg { -x } else { x })
}

/// Ein Wert: immer als Gleitkommazahl, dazu exakt, wenn möglich.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct Val {
    pub(crate) x: f64,
    pub(crate) r: Option<Rat>,
}

impl Val {
    pub(crate) fn float(x: f64) -> CResult<Self> {
        if !x.is_finite() {
            return Err(CalcError::Math);
        }
        Ok(Self { x, r: None })
    }

    pub(crate) fn of(r: Rat) -> Self {
        Self {
            x: r.value(),
            r: Some(r),
        }
    }

    pub(crate) fn int(n: i128) -> Self {
        Self::of(Rat::int(n))
    }

    /// Exakt, wenn der Bruch gebildet werden konnte, sonst die Gleitkommazahl.
    fn exact_or(r: Option<Rat>, x: f64) -> CResult<Self> {
        match r {
            Some(r) => Ok(Self::of(r)),
            None => Self::float(x),
        }
    }
}

impl Default for Val {
    fn default() -> Self {
        Self::int(0)
    }
}

/// Der nächste Bruch mit kleinem Nenner, wenn er die Zahl (fast) genau trifft.
pub(crate) fn guess_rat(x: f64, max_den: i64) -> Option<Rat> {
    if !x.is_finite() || x.abs() > 1e15 {
        return None;
    }
    let sign: i64 = if x < 0.0 { -1 } else { 1 };
    let mut a = x.abs();
    let (mut h0, mut h1, mut k0, mut k1): (i64, i64, i64, i64) = (1, 0, 0, 1);
    for _ in 0..40 {
        let ai = a.floor();
        if ai > 1e15 {
            break;
        }
        let ai = ai as i64;
        let h2 = ai.checked_mul(h0)?.checked_add(h1)?;
        let k2 = ai.checked_mul(k0)?.checked_add(k1)?;
        if k2 > max_den {
            break;
        }
        (h1, h0, k1, k0) = (h0, h2, k0, k2);
        if (x.abs() - h0 as f64 / k0 as f64).abs() <= 1e-12 * x.abs().max(1.0) {
            return Rat::new((sign * h0) as i128, k0 as i128);
        }
        let frac = a - ai as f64;
        if frac < 1e-15 {
            break;
        }
        a = 1.0 / frac;
    }
    None
}

// ————————————————————————————————————————— Rechnen

fn add(a: Val, b: Val) -> CResult<Val> {
    Val::exact_or(a.r.zip(b.r).and_then(|(x, y)| x.add(&y)), a.x + b.x)
}
fn sub(a: Val, b: Val) -> CResult<Val> {
    Val::exact_or(a.r.zip(b.r).and_then(|(x, y)| x.sub(&y)), a.x - b.x)
}
fn mul(a: Val, b: Val) -> CResult<Val> {
    Val::exact_or(a.r.zip(b.r).and_then(|(x, y)| x.mul(&y)), a.x * b.x)
}
fn div(a: Val, b: Val) -> CResult<Val> {
    if b.x == 0.0 && b.r.is_none_or(|r| r.n == 0) {
        return Err(CalcError::Math);
    }
    if let Some(r) = b.r
        && r.n == 0
    {
        return Err(CalcError::Math);
    }
    Val::exact_or(a.r.zip(b.r).and_then(|(x, y)| x.div(&y)), a.x / b.x)
}
fn neg(a: Val) -> CResult<Val> {
    Val::exact_or(a.r.map(|r| r.neg()), -a.x)
}

fn rat_pow(r: Rat, k: u32) -> Option<Rat> {
    Rat::new(r.n.checked_pow(k)?, r.d.checked_pow(k)?)
}

fn pow(a: Val, b: Val) -> CResult<Val> {
    if let (Some(ar), Some(br)) = (a.r, b.r) {
        if br.is_int() && (-200..=200).contains(&br.n) {
            let e = br.n;
            if ar.n == 0 && e < 0 {
                return Err(CalcError::Math);
            }
            let k = e.unsigned_abs() as u32;
            if let Some(mut r) = rat_pow(ar, k) {
                if e < 0 {
                    r = Rat::new(r.d, r.n).ok_or(CalcError::Math)?;
                }
                return Ok(Val::of(r));
            }
        }
        // Rationaler Exponent auf rationaler Basis: 8^(1/3) = 2 exakt, wenn die Wurzel glatt aufgeht.
        if (br.d == 2 || br.d == 3) && br.n > -50 && br.n < 50 {
            let root = if br.d == 2 {
                sqrt_val(a)?
            } else {
                cbrt_val(a)?
            };
            if root.r.is_some() {
                return pow(root, Val::int(br.n));
            }
        }
    }
    if a.x < 0.0
        && let Some(br) = b.r
        && !br.is_int()
    {
        // Ungerader Nenner: reelle Wurzel einer negativen Zahl.
        if br.d % 2 == 1 {
            let v = -(-a.x).powf(b.x);
            return Val::float(if br.n % 2 == 0 { -v } else { v });
        }
        return Err(CalcError::Math);
    }
    let v = a.x.powf(b.x);
    if v.is_nan() {
        return Err(CalcError::Math);
    }
    Val::float(v)
}

fn sqrt_val(a: Val) -> CResult<Val> {
    if a.x < 0.0 {
        return Err(CalcError::Math);
    }
    if let Some(r) = a.r
        && let (Some(n), Some(d)) = (isqrt(r.n), isqrt(r.d))
        && let Some(r) = Rat::new(n, d)
    {
        return Ok(Val::of(r));
    }
    Val::float(a.x.sqrt())
}

fn cbrt_val(a: Val) -> CResult<Val> {
    if let Some(r) = a.r
        && let (Some(n), Some(d)) = (icbrt(r.n), icbrt(r.d))
        && let Some(r) = Rat::new(n, d)
    {
        return Ok(Val::of(r));
    }
    Val::float(a.x.cbrt())
}

fn factorial(a: Val) -> CResult<Val> {
    let Some(r) = a.r.filter(|r| r.is_int() && r.n >= 0 && r.n <= 69) else {
        return Err(CalcError::Math);
    };
    let mut exact = Some(1_i128);
    let mut f = 1.0_f64;
    for i in 2..=r.n {
        exact = exact.and_then(|e| e.checked_mul(i));
        f *= i as f64;
    }
    Val::exact_or(exact.and_then(|e| Rat::new(e, 1)), f)
}

fn int_arg(v: &Val) -> CResult<i128> {
    match v.r {
        Some(r) if r.is_int() && r.n >= 0 => Ok(r.n),
        _ => Err(CalcError::Math),
    }
}

fn n_p_r(n: Val, r: Val) -> CResult<Val> {
    let (n, r) = (int_arg(&n)?, int_arg(&r)?);
    if r > n || n >= 10_i128.pow(10) {
        return Err(CalcError::Math);
    }
    let mut exact = Some(1_i128);
    let mut f = 1.0_f64;
    for i in 0..r {
        exact = exact.and_then(|e| e.checked_mul(n - i));
        f *= (n - i) as f64;
    }
    Val::exact_or(exact.and_then(|e| Rat::new(e, 1)), f)
}

fn n_c_r(n: Val, r: Val) -> CResult<Val> {
    let (ni, ri) = (int_arg(&n)?, int_arg(&r)?);
    if ri > ni || ni >= 10_i128.pow(10) {
        return Err(CalcError::Math);
    }
    // Schrittweise, damit die Zwischenwerte klein bleiben: C(n, k) = C(n, k-1) · (n-k+1) / k
    let k = ri.min(ni - ri);
    let mut exact = Some(1_i128);
    let mut f = 1.0_f64;
    for i in 1..=k {
        exact = exact.and_then(|e| e.checked_mul(ni - k + i)).map(|e| e / i);
        f = f * (ni - k + i) as f64 / i as f64;
    }
    Val::exact_or(exact.and_then(|e| Rat::new(e, 1)), f.round())
}

/// Ergebnis einer transzendenten Funktion: exakt, wenn es ein einfacher Bruch ist (sin 30° = 1/2).
fn soft(x: f64) -> CResult<Val> {
    if !x.is_finite() {
        return Err(CalcError::Math);
    }
    let snapped = if x.abs() < 1e-13 { 0.0 } else { x };
    match guess_rat(snapped, 100) {
        Some(r) => Ok(Val::of(r)),
        None => Val::float(snapped),
    }
}

fn to_rad(x: f64, angle: Angle) -> f64 {
    match angle {
        Angle::Deg => x * PI / 180.0,
        Angle::Gra => x * PI / 200.0,
        Angle::Rad => x,
    }
}

fn from_rad(x: f64, angle: Angle) -> f64 {
    match angle {
        Angle::Deg => x * 180.0 / PI,
        Angle::Gra => x * 200.0 / PI,
        Angle::Rad => x,
    }
}

/// Winkelfunktionen. Bei Vielfachen von 90° (oder 100 gon) wird genau gerechnet, damit
/// tan 90° einen Fehler gibt und cos 90° genau null ist, nicht 6e-17.
fn trig(name: &str, a: Val, angle: Angle) -> CResult<Val> {
    let quarter = match angle {
        Angle::Deg => 90.0,
        Angle::Gra => 100.0,
        Angle::Rad => PI / 2.0,
    };
    let q = a.x / quarter;
    if angle != Angle::Rad && (q - q.round()).abs() < 1e-12 {
        let k = (((q.round() as i64) % 4) + 4) % 4;
        match name {
            "sin" => return Ok(Val::int([0, 1, 0, -1][k as usize])),
            "cos" => return Ok(Val::int([1, 0, -1, 0][k as usize])),
            "tan" => {
                if k % 2 == 1 {
                    return Err(CalcError::Math);
                }
                return Ok(Val::int(0));
            }
            _ => {}
        }
    }
    let r = to_rad(a.x, angle);
    let v = match name {
        "sin" => r.sin(),
        "cos" => r.cos(),
        _ => {
            if r.cos().abs() < 1e-15 {
                return Err(CalcError::Math);
            }
            r.tan()
        }
    };
    soft(v)
}

// ————————————————————————————————————————— Zerlegen

#[derive(Debug, Clone)]
enum Node {
    Num(Val),
    Bin(&'static str, Box<Node>, Box<Node>),
    Neg(Box<Node>),
    Post(String, Box<Node>),
    Fn(String, Vec<Node>),
}

#[derive(Debug, Clone)]
pub(crate) struct Env {
    pub(crate) ans: Val,
    pub(crate) vars: std::collections::BTreeMap<String, Val>,
    pub(crate) mode: CalcMode,
}

pub(crate) const FUNCS: &[&str] = &[
    "sin(", "cos(", "tan(", "asin(", "acos(", "atan(", "sinh(", "cosh(", "tanh(", "asinh(",
    "acosh(", "atanh(", "log(", "ln(", "√(", "∛(", "10^(", "e^(", "Abs(", "Rnd(", "frac(", "root(",
    "logb(", "mixed(",
];
const POSTFIX: &[&str] = &["²", "³", "⁻¹", "!", "%"];
const CONSTS: &[&str] = &["π", "e", "Ans", "Ran#"];
pub(crate) const VARIABLES: &[&str] = &["A", "B", "C", "D", "E", "F", "X", "Y", "M"];

fn is_digit(t: Option<&str>) -> bool {
    t.is_some_and(|t| t.len() == 1 && t.as_bytes()[0].is_ascii_digit())
}

/// Ob ein Token einen Wert beginnt — dann steht zwischen zwei Werten ein stilles Mal.
fn starts_atom(t: Option<&str>) -> bool {
    let Some(t) = t else { return false };
    is_digit(Some(t))
        || t == "."
        || t == "("
        || FUNCS.contains(&t)
        || CONSTS.contains(&t)
        || is_variable(t)
}

/// Variablen sind Großbuchstaben; „E“ ist im Token-Strom aber der Exponent (×10^).
/// Die Variable E heißt im Token-Strom deshalb „var:E“.
fn is_variable(t: &str) -> bool {
    t.strip_prefix("var:")
        .is_some_and(|v| VARIABLES.contains(&v))
}

struct Parser<'a> {
    tokens: Vec<&'a str>,
    i: usize,
    depth: usize,
    env: &'a Env,
    random: &'a mut dyn FnMut() -> f64,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a str> {
        self.tokens.get(self.i).copied()
    }

    fn take(&mut self) -> Option<&'a str> {
        let t = self.peek();
        self.i += 1;
        t
    }

    fn close(&mut self) -> CResult<()> {
        match self.peek() {
            Some(")") => {
                self.i += 1;
                Ok(())
            }
            None => Ok(()),
            _ => Err(CalcError::Syntax),
        }
    }

    fn number(&mut self) -> CResult<Node> {
        let mut s = String::new();
        while is_digit(self.peek()) {
            s.push_str(self.take().unwrap());
        }
        if self.peek() == Some(".") {
            self.take();
            s.push('.');
            while is_digit(self.peek()) {
                s.push_str(self.take().unwrap());
            }
        }
        if s.is_empty() || s == "." {
            return Err(CalcError::Syntax);
        }
        if self.peek() == Some(".") {
            return Err(CalcError::Syntax);
        }
        let mut v = decimal_val(&s)?;
        if self.peek() == Some("E") {
            self.take();
            let mut sign = 1;
            if matches!(self.peek(), Some("-") | Some("neg")) {
                self.take();
                sign = -1;
            }
            let mut e = String::new();
            while is_digit(self.peek()) {
                e.push_str(self.take().unwrap());
            }
            if e.is_empty() {
                return Err(CalcError::Syntax);
            }
            let k: i32 = e.parse::<i32>().map_err(|_| CalcError::Math)? * sign;
            if !(-99..=99).contains(&k) {
                return Err(CalcError::Math);
            }
            v = mul(v, pow(Val::int(10), Val::int(k as i128))?)?;
        }
        Ok(Node::Num(v))
    }

    fn atom(&mut self) -> CResult<Node> {
        self.depth += 1;
        if self.depth > 60 {
            return Err(CalcError::Stack);
        }
        let res = self.atom_inner();
        self.depth -= 1;
        res
    }

    fn atom_inner(&mut self) -> CResult<Node> {
        let Some(t) = self.peek() else {
            return Err(CalcError::Syntax);
        };
        if is_digit(Some(t)) || t == "." {
            return self.number();
        }
        if t == "E" {
            // „×10^“ ohne Zahl davor heißt 1×10^…
            self.tokens.insert(self.i, "1");
            return self.number();
        }
        if t == "(" {
            self.take();
            let e = self.expr()?;
            self.close()?;
            return Ok(e);
        }
        if CONSTS.contains(&t) {
            self.take();
            return Ok(Node::Num(match t {
                "π" => Val::float(PI)?,
                "e" => Val::float(E)?,
                "Ans" => self.env.ans,
                // Ran#: Zufallszahl mit drei Nachkommastellen.
                _ => {
                    let r = ((self.random)() * 1000.0).floor() as i128;
                    Val::of(Rat::new(r, 1000).ok_or(CalcError::Math)?)
                }
            }));
        }
        if is_variable(t) {
            self.take();
            let name = &t[4..];
            return Ok(Node::Num(
                self.env.vars.get(name).copied().unwrap_or_default(),
            ));
        }
        if FUNCS.contains(&t) {
            self.take();
            let mut args = vec![self.expr()?];
            while self.peek() == Some(",") {
                self.take();
                args.push(self.expr()?);
            }
            self.close()?;
            return Ok(Node::Fn(t[..t.len() - 1].to_string(), args));
        }
        Err(CalcError::Syntax)
    }

    fn postfix(&mut self) -> CResult<Node> {
        let mut a = self.atom()?;
        loop {
            match self.peek() {
                Some(t) if POSTFIX.contains(&t) => {
                    self.take();
                    a = Node::Post(t.to_string(), Box::new(a));
                }
                Some("^(") => {
                    self.take();
                    let e = self.expr()?;
                    self.close()?;
                    a = Node::Bin("^", Box::new(a), Box::new(e));
                }
                _ => return Ok(a),
            }
        }
    }

    fn unary(&mut self) -> CResult<Node> {
        match self.peek() {
            Some("neg") | Some("-") => {
                self.take();
                Ok(Node::Neg(Box::new(self.unary()?)))
            }
            Some("+") => {
                self.take();
                self.unary()
            }
            _ => self.postfix(),
        }
    }

    /// Mal ohne Zeichen (2π, 3sin(30), 2(1+1)) bindet stärker als × und ÷: 1÷2π = 1/(2π).
    fn implicit(&mut self) -> CResult<Node> {
        let mut a = self.unary()?;
        while starts_atom(self.peek()) {
            a = Node::Bin("×", Box::new(a), Box::new(self.unary()?));
        }
        Ok(a)
    }

    fn comb(&mut self) -> CResult<Node> {
        let mut a = self.implicit()?;
        while let Some(op @ ("nCr" | "nPr")) = self.peek() {
            self.take();
            let op = if op == "nCr" { "nCr" } else { "nPr" };
            a = Node::Bin(op, Box::new(a), Box::new(self.implicit()?));
        }
        Ok(a)
    }

    fn term(&mut self) -> CResult<Node> {
        let mut a = self.comb()?;
        while let Some(op @ ("×" | "÷")) = self.peek() {
            self.take();
            let op = if op == "×" { "×" } else { "÷" };
            a = Node::Bin(op, Box::new(a), Box::new(self.comb()?));
        }
        Ok(a)
    }

    fn expr(&mut self) -> CResult<Node> {
        let mut a = self.term()?;
        while let Some(op @ ("+" | "-")) = self.peek() {
            self.take();
            let op = if op == "+" { "+" } else { "-" };
            a = Node::Bin(op, Box::new(a), Box::new(self.term()?));
        }
        Ok(a)
    }
}

fn decimal_val(s: &str) -> CResult<Val> {
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    let digits = format!("{}{}", if int.is_empty() { "0" } else { int }, frac);
    let x: f64 = s
        .trim_end_matches('.')
        .parse()
        .unwrap_or_else(|_| format!("0{s}").parse().unwrap_or(0.0));
    let r = digits.parse::<i128>().ok().and_then(|n| {
        let d = 10_i128.checked_pow(frac.len() as u32)?;
        Rat::new(n, d)
    });
    Val::exact_or(r, x)
}

fn evaluate(n: &Node, env: &Env) -> CResult<Val> {
    match n {
        Node::Num(v) => Ok(*v),
        Node::Neg(a) => neg(evaluate(a, env)?),
        Node::Post(op, a) => {
            let a = evaluate(a, env)?;
            match op.as_str() {
                "²" => mul(a, a),
                "³" => mul(mul(a, a)?, a),
                "⁻¹" => div(Val::int(1), a),
                "!" => factorial(a),
                _ => div(a, Val::int(100)),
            }
        }
        Node::Bin(op, a, b) => {
            let (a, b) = (evaluate(a, env)?, evaluate(b, env)?);
            match *op {
                "+" => add(a, b),
                "-" => sub(a, b),
                "×" => mul(a, b),
                "÷" => div(a, b),
                "^" => pow(a, b),
                "nCr" => n_c_r(a, b),
                "nPr" => n_p_r(a, b),
                _ => Err(CalcError::Syntax),
            }
        }
        Node::Fn(name, args) => {
            let vals = args
                .iter()
                .map(|a| evaluate(a, env))
                .collect::<CResult<Vec<_>>>()?;
            func(name, &vals, env)
        }
    }
}

fn func(name: &str, a: &[Val], env: &Env) -> CResult<Val> {
    let need = match name {
        "frac" | "root" | "logb" => 2,
        "mixed" => 3,
        _ => 1,
    };
    if a.len() != need {
        return Err(CalcError::Syntax);
    }
    let x = a[0];
    let angle = env.mode.angle;
    match name {
        "sin" | "cos" | "tan" => trig(name, x, angle),
        "asin" | "acos" => {
            if x.x < -1.0 - 1e-12 || x.x > 1.0 + 1e-12 {
                return Err(CalcError::Math);
            }
            let c = x.x.clamp(-1.0, 1.0);
            soft(from_rad(
                if name == "asin" { c.asin() } else { c.acos() },
                angle,
            ))
        }
        "atan" => soft(from_rad(x.x.atan(), angle)),
        "sinh" => soft(x.x.sinh()),
        "cosh" => soft(x.x.cosh()),
        "tanh" => soft(x.x.tanh()),
        "asinh" => soft(x.x.asinh()),
        "acosh" => {
            if x.x < 1.0 {
                return Err(CalcError::Math);
            }
            soft(x.x.acosh())
        }
        "atanh" => {
            if x.x.abs() >= 1.0 {
                return Err(CalcError::Math);
            }
            soft(x.x.atanh())
        }
        "log" => {
            if x.x <= 0.0 {
                return Err(CalcError::Math);
            }
            soft(x.x.log10())
        }
        "ln" => {
            if x.x <= 0.0 {
                return Err(CalcError::Math);
            }
            soft(x.x.ln())
        }
        "logb" => {
            let (b, v) = (a[0], a[1]);
            if b.x <= 0.0 || b.x == 1.0 || v.x <= 0.0 {
                return Err(CalcError::Math);
            }
            soft(v.x.ln() / b.x.ln())
        }
        "√" => sqrt_val(x),
        "∛" => cbrt_val(x),
        "root" => {
            let (k, v) = (a[0], a[1]);
            if k.x == 0.0 {
                return Err(CalcError::Math);
            }
            match k.r {
                Some(r) if r.is_int() && r.n == 2 => sqrt_val(v),
                Some(r) if r.is_int() && r.n == 3 => cbrt_val(v),
                Some(r) if r.n != 0 => pow(v, Val::of(Rat::new(r.d, r.n).ok_or(CalcError::Math)?)),
                _ => pow(v, div(Val::int(1), k)?),
            }
        }
        "10^" => pow(Val::int(10), x),
        "e^" => soft(x.x.exp()),
        "Abs" => Val::exact_or(x.r.map(|r| if r.n < 0 { r.neg() } else { r }), x.x.abs()),
        "Rnd" => round_to_display(x, &env.mode),
        "frac" => div(a[0], a[1]),
        "mixed" => {
            let whole = a[0];
            let f = div(a[1], a[2])?;
            if whole.x < 0.0 {
                sub(whole, f)
            } else {
                add(whole, f)
            }
        }
        _ => Err(CalcError::Syntax),
    }
}

/// „Rnd“: auf die angezeigten Stellen runden (bei Fix und Sci), sonst auf zehn gültige.
fn round_to_display(v: Val, mode: &CalcMode) -> CResult<Val> {
    if mode.format == Format::Fix {
        return decimal_val(&format!("{:.*}", mode.digits as usize, v.x).replace('-', ""))
            .and_then(|r| if v.x < 0.0 { neg(r) } else { Ok(r) });
    }
    let p = if mode.format == Format::Sci {
        mode.digits.max(1)
    } else {
        10
    };
    let rounded: f64 = format!("{:.*e}", (p - 1) as usize, v.x)
        .parse()
        .map_err(|_| CalcError::Math)?;
    Ok(guess_rat(rounded, 10_i64.pow(9))
        .map(Val::of)
        .unwrap_or(Val::float(rounded)?))
}

/// Rechnet eine Eingabe.
pub(crate) fn run(tokens: &[String], env: &Env, random: &mut dyn FnMut() -> f64) -> CResult<Val> {
    if tokens.is_empty() {
        return Err(CalcError::Syntax);
    }
    let mut p = Parser {
        tokens: tokens.iter().map(|s| s.as_str()).collect(),
        i: 0,
        depth: 0,
        env,
        random,
    };
    let tree = p.expr()?;
    if p.i < p.tokens.len() {
        return Err(CalcError::Syntax);
    }
    let v = evaluate(&tree, env)?;
    if !v.x.is_finite() || v.x.abs() >= 1e100 {
        return Err(CalcError::Math);
    }
    Ok(v)
}

// ————————————————————————————————————————— Ausgabe

/// Was die Anzeige rechts unten zeigt.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Shown {
    Dec(String),
    Sci {
        mant: String,
        exp: i32,
    },
    Frac {
        neg: bool,
        whole: Option<String>,
        num: String,
        den: String,
    },
    /// a√b / c
    Surd {
        neg: bool,
        a: String,
        b: String,
        c: String,
    },
    /// aπ / c
    Pi {
        neg: bool,
        a: String,
        c: String,
    },
}

/// Die exakte Form, wenn es eine gibt: Bruch, Wurzel oder Vielfaches von π.
pub(crate) fn exact_form(v: &Val, mode: &CalcMode, tokens: &[String]) -> Option<Shown> {
    if !mode.math {
        return None;
    }
    if let Some(r) = v.r {
        if r.is_int() {
            return None;
        }
        let num = r.n.abs();
        // Sehr lange Brüche (Ergebnis einer Dezimalzahl mit vielen Stellen) als Dezimalzahl.
        if num.to_string().len() + r.d.to_string().len() > 10 {
            return None;
        }
        if mode.mixed && num > r.d {
            return Some(Shown::Frac {
                neg: r.n < 0,
                whole: Some((num / r.d).to_string()),
                num: (num % r.d).to_string(),
                den: r.d.to_string(),
            });
        }
        return Some(Shown::Frac {
            neg: r.n < 0,
            whole: None,
            num: num.to_string(),
            den: r.d.to_string(),
        });
    }
    let x = v.x;
    if tokens.iter().any(|t| t == "π")
        && let Some(r) = guess_rat(x / PI, 1000)
        && r.n != 0
    {
        let a = r.n.abs();
        if a < 1000 {
            return Some(Shown::Pi {
                neg: r.n < 0,
                a: if a == 1 { String::new() } else { a.to_string() },
                c: if r.d == 1 {
                    String::new()
                } else {
                    r.d.to_string()
                },
            });
        }
    }
    let has_root = tokens.iter().any(|t| {
        matches!(
            t.as_str(),
            "√(" | "root(" | "^(" | "∛(" | "sin(" | "cos(" | "tan(" | "asin(" | "acos(" | "atan("
        )
    });
    if has_root
        && let Some(sq) = guess_rat(x * x, 10000)
        && sq.n > 0
    {
        // √(p/q) = √(p·q)/q, dann Quadratfaktoren herausziehen.
        let mut inside = sq.n * sq.d;
        let mut a: i128 = 1;
        let mut f: i128 = 2;
        while f * f <= inside && f < 1000 {
            while inside % (f * f) == 0 {
                inside /= f * f;
                a *= f;
            }
            f += 1;
        }
        if let Some(r) = Rat::new(a, sq.d)
            && inside > 1
            && inside < 10000
            && r.n < 10000
            && r.d < 10000
        {
            return Some(Shown::Surd {
                neg: x < 0.0,
                a: if r.n == 1 {
                    String::new()
                } else {
                    r.n.to_string()
                },
                b: inside.to_string(),
                c: if r.d == 1 {
                    String::new()
                } else {
                    r.d.to_string()
                },
            });
        }
    }
    None
}

/// Zahl mit höchstens `p` gültigen Stellen, ohne Exponent und ohne überflüssige Nullen.
fn precision(x: f64, p: usize) -> f64 {
    format!("{:.*e}", p.saturating_sub(1), x)
        .parse()
        .unwrap_or(x)
}

fn trim_number(x: f64) -> String {
    let mut s = format!("{x}");
    if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if s == "-0" { "0".to_string() } else { s }
}

fn sci_of(x: f64) -> Shown {
    let x = precision(x, 10);
    let e = x.abs().log10().floor() as i32;
    let mut mant = x / 10_f64.powi(e);
    let mut e = e;
    if mant.abs() >= 10.0 - 1e-12 {
        mant /= 10.0;
        e += 1;
    }
    Shown::Sci {
        mant: trim_number(precision(mant, 10)),
        exp: e,
    }
}

/// Dezimale Form nach Anzeigeformat. `eng`: Exponent als Vielfaches von 3, um so viele Stufen verschoben.
pub(crate) fn decimal_form(x: f64, mode: &CalcMode, eng: Option<i32>) -> Shown {
    if x == 0.0 {
        return if mode.format == Format::Fix {
            Shown::Dec(format!("{:.*}", mode.digits as usize, 0.0))
        } else {
            Shown::Dec("0".to_string())
        };
    }
    if let Some(eng) = eng {
        let e0 = (x.abs().log10() / 3.0).floor() as i32 * 3 + eng * 3;
        let mant = x / 10_f64.powi(e0);
        return Shown::Sci {
            mant: trim_number(precision(mant, 10)),
            exp: e0,
        };
    }
    let ax = x.abs();
    match mode.format {
        Format::Sci => {
            let s = format!("{:.*e}", mode.digits.max(1) as usize - 1, x);
            let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
            Shown::Sci {
                mant: m.to_string(),
                exp: e.parse().unwrap_or(0),
            }
        }
        Format::Fix => {
            if ax >= 1e10 {
                sci_of(x)
            } else {
                Shown::Dec(format!("{:.*}", mode.digits as usize, x))
            }
        }
        _ => {
            let small = if mode.format == Format::Norm1 {
                1e-2
            } else {
                1e-9
            };
            if ax < small || ax >= 1e10 {
                sci_of(x)
            } else {
                Shown::Dec(trim_number(precision(x, 10)))
            }
        }
    }
}

/// Als Text, für Verlauf und Zwischenablage.
pub(crate) fn shown_text(s: &Shown) -> String {
    let sign = |neg: bool| if neg { "-" } else { "" };
    match s {
        Shown::Dec(t) => t.clone(),
        Shown::Sci { mant, exp } => format!("{mant}×10^{exp}"),
        Shown::Frac {
            neg,
            whole,
            num,
            den,
        } => format!(
            "{}{}{num}/{den}",
            sign(*neg),
            whole.as_ref().map(|w| format!("{w} ")).unwrap_or_default()
        ),
        Shown::Surd { neg, a, b, c } => format!(
            "{}{a}√{b}{}",
            sign(*neg),
            if c.is_empty() {
                String::new()
            } else {
                format!("/{c}")
            }
        ),
        Shown::Pi { neg, a, c } => format!(
            "{}{a}π{}",
            sign(*neg),
            if c.is_empty() {
                String::new()
            } else {
                format!("/{c}")
            }
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calc(t: &[&str]) -> CResult<Val> {
        let env = Env {
            ans: Val::int(0),
            vars: Default::default(),
            mode: CalcMode::default(),
        };
        let tokens: Vec<String> = t.iter().map(|s| s.to_string()).collect();
        run(&tokens, &env, &mut || 0.5)
    }

    fn shown(t: &[&str]) -> String {
        let v = calc(t).unwrap();
        let mode = CalcMode::default();
        let tokens: Vec<String> = t.iter().map(|s| s.to_string()).collect();
        shown_text(&exact_form(&v, &mode, &tokens).unwrap_or(decimal_form(v.x, &mode, None)))
    }

    #[test]
    fn fractions_are_exact() {
        assert_eq!(
            shown(&[
                "frac(", "1", ",", "3", ")", "+", "frac(", "1", ",", "6", ")"
            ]),
            "1/2"
        );
        assert_eq!(shown(&["1", "÷", "2", "π"]), "0.1591549431");
        assert_eq!(shown(&["mixed(", "1", ",", "1", ",", "2", ")"]), "3/2");
    }

    #[test]
    fn precedence_and_implicit() {
        assert_eq!(shown(&["2", "+", "3", "×", "4"]), "14");
        assert_eq!(shown(&["2", "(", "1", "+", "1", ")"]), "4");
        assert_eq!(shown(&["2", "^(", "1", "0", ")"]), "1024");
        assert_eq!(shown(&["neg", "3", "²"]), "-9");
    }

    #[test]
    fn roots_and_trig() {
        assert_eq!(shown(&["√(", "5", "0", ")"]), "5√2");
        assert_eq!(shown(&["sin(", "3", "0", ")"]), "1/2");
        assert_eq!(shown(&["cos(", "9", "0", ")"]), "0");
        assert!(calc(&["tan(", "9", "0", ")"]).is_err());
        assert_eq!(shown(&["root(", "3", ",", "2", "7", ")"]), "3");
        assert_eq!(shown(&["π", "÷", "3"]), "π/3");
    }

    #[test]
    fn combinatorics_and_errors() {
        assert_eq!(shown(&["5", "nCr", "2"]), "10");
        assert_eq!(shown(&["5", "nPr", "2"]), "20");
        assert_eq!(shown(&["5", "!"]), "120");
        assert_eq!(calc(&["1", "÷", "0"]), Err(CalcError::Math));
        assert_eq!(calc(&["1", "+"]), Err(CalcError::Syntax));
        assert_eq!(shown(&["1", "E", "3"]), "1000");
        assert_eq!(shown(&["0", ".", "1", "+", "0", ".", "2"]), "3/10");
    }

    #[test]
    fn decimal_output() {
        let m = CalcMode::default();
        assert_eq!(
            shown_text(&decimal_form(1.0 / 3.0, &m, None)),
            "0.3333333333"
        );
        assert_eq!(shown_text(&decimal_form(1e12, &m, None)), "1×10^12");
        assert_eq!(
            shown_text(&decimal_form(12345.0, &m, Some(0))),
            "12.345×10^3"
        );
    }
}
