//! The window's texts in English and Swedish: Fluent messages from
//! `i18n/en.ftl` and `i18n/sv.ftl`, embedded in the program, and the
//! language they are shown in.
//!
//! A text is always looked up with the `t` macro and a literal message id,
//! so the tests can check that every id the code uses exists. A message
//! missing in Swedish falls back to English, and one missing in both shows
//! its id.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{LazyLock, Mutex};

use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource};
pub(crate) use fondkoll_data::Language;

const EN: &str = include_str!("../i18n/en.ftl");
const SV: &str = include_str!("../i18n/sv.ftl");

/// The languages offered in Settings, each named in its own language.
pub(crate) const LANGUAGES: [(Language, &str); 2] = [(Language::En, "English"), (Language::Sv, "Svenska")];

/// The window's language. An atomic, so the engine thread can word alerts.
static CURRENT: AtomicU8 = AtomicU8::new(0);

static BUNDLES: LazyLock<[FluentBundle<FluentResource>; 2]> = LazyLock::new(|| [bundle("en", EN), bundle("sv", SV)]);

/// Ids already warned about, so a missing message is logged once.
static WARNED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

pub(crate) fn set_language(l: Language) {
    CURRENT.store(index(l) as u8, Ordering::Relaxed);
}

pub(crate) fn language() -> Language {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Language::Sv,
        _ => Language::En,
    }
}

/// A value for a message's variable. Numbers that choose a plural form are
/// counts; numbers formatted by `locale` are text.
#[derive(Debug, Clone)]
pub(crate) enum Arg {
    Text(String),
    Count(i64),
}

impl From<&str> for Arg {
    fn from(s: &str) -> Self {
        Arg::Text(s.to_owned())
    }
}

impl From<String> for Arg {
    fn from(s: String) -> Self {
        Arg::Text(s)
    }
}

impl From<&String> for Arg {
    fn from(s: &String) -> Self {
        Arg::Text(s.clone())
    }
}

impl From<usize> for Arg {
    fn from(n: usize) -> Self {
        Arg::Count(i64::try_from(n).unwrap_or(i64::MAX))
    }
}

impl From<u32> for Arg {
    fn from(n: u32) -> Self {
        Arg::Count(n.into())
    }
}

impl From<i64> for Arg {
    fn from(n: i64) -> Self {
        Arg::Count(n)
    }
}

impl From<i32> for Arg {
    fn from(n: i32) -> Self {
        Arg::Count(n.into())
    }
}

/// Message `id` in `lang`, else in English, else the id itself.
pub(crate) fn tr_in(lang: Language, id: &str, args: &[(&str, Arg)]) -> String {
    if let Some(s) = format(lang, id, args) {
        return s;
    }
    if lang != Language::En
        && let Some(s) = format(Language::En, id, args)
    {
        warn_once(id, "missing in Swedish");
        return s;
    }
    warn_once(id, "missing");
    id.to_owned()
}

/// Message `id` in the window's language.
pub(crate) fn tr(id: &str, args: &[(&str, Arg)]) -> String {
    tr_in(language(), id, args)
}

/// A message in the window's language, from a literal id and optional
/// `name = value` variables.
macro_rules! t {
    ($id:literal) => {
        $crate::i18n::tr($id, &[])
    };
    ($id:literal, $($k:ident = $v:expr),+ $(,)?) => {
        $crate::i18n::tr($id, &[$((stringify!($k), $crate::i18n::Arg::from($v))),+])
    };
}

/// A message in a given language, as `t` otherwise.
macro_rules! t_in {
    ($lang:expr, $id:literal) => {
        $crate::i18n::tr_in($lang, $id, &[])
    };
    ($lang:expr, $id:literal, $($k:ident = $v:expr),+ $(,)?) => {
        $crate::i18n::tr_in($lang, $id, &[$((stringify!($k), $crate::i18n::Arg::from($v))),+])
    };
}

fn index(l: Language) -> usize {
    match l {
        Language::En => 0,
        Language::Sv => 1,
    }
}

fn bundle(code: &str, text: &str) -> FluentBundle<FluentResource> {
    let id: unic_langid::LanguageIdentifier = code.parse().expect("valid language id");
    let mut b = FluentBundle::new_concurrent(vec![id]);
    // egui would draw the isolation marks around each variable as boxes.
    b.set_use_isolating(false);
    let res = FluentResource::try_new(text.to_owned()).unwrap_or_else(|(_, e)| panic!("{code}.ftl: {e:?}"));
    b.add_resource(res).unwrap_or_else(|e| panic!("{code}.ftl: {e:?}"));
    b
}

fn format(lang: Language, id: &str, args: &[(&str, Arg)]) -> Option<String> {
    let b = &BUNDLES[index(lang)];
    let pattern = b.get_message(id)?.value()?;
    let mut fa = FluentArgs::new();
    for (k, v) in args {
        match v {
            Arg::Text(s) => fa.set(*k, s.clone()),
            Arg::Count(n) => fa.set(*k, *n),
        }
    }
    let mut errors = Vec::new();
    let s = b.format_pattern(pattern, Some(&fa), &mut errors).into_owned();
    if !errors.is_empty() {
        warn_once(id, &format!("{errors:?}"));
    }
    Some(s)
}

fn warn_once(id: &str, what: &str) {
    if let Ok(mut w) = WARNED.lock()
        && w.insert(id.to_owned())
    {
        tracing::warn!(id, "message {what}");
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    use fluent_syntax::ast;

    use super::*;

    type Vars = BTreeMap<String, BTreeSet<String>>;

    /// Message and term ids with the variables each uses.
    fn messages(text: &str) -> Vars {
        let res = fluent_syntax::parser::parse(text).unwrap_or_else(|(_, e)| panic!("{e:?}"));
        let mut out = Vars::new();
        for entry in &res.body {
            let (id, value, attributes) = match entry {
                ast::Entry::Message(m) => (m.id.name.to_owned(), m.value.as_ref(), &m.attributes),
                ast::Entry::Term(t) => (format!("-{}", t.id.name), Some(&t.value), &t.attributes),
                _ => continue,
            };
            let mut vars = BTreeSet::new();
            if let Some(p) = value {
                pattern_vars(p, &mut vars);
            }
            for a in attributes {
                pattern_vars(&a.value, &mut vars);
            }
            out.insert(id, vars);
        }
        out
    }

    fn pattern_vars(p: &ast::Pattern<&str>, vars: &mut BTreeSet<String>) {
        for e in &p.elements {
            if let ast::PatternElement::Placeable { expression } = e {
                expression_vars(expression, vars);
            }
        }
    }

    fn expression_vars(e: &ast::Expression<&str>, vars: &mut BTreeSet<String>) {
        match e {
            ast::Expression::Select { selector, variants } => {
                inline_vars(selector, vars);
                for v in variants {
                    pattern_vars(&v.value, vars);
                }
            }
            ast::Expression::Inline(i) => inline_vars(i, vars),
        }
    }

    fn inline_vars(e: &ast::InlineExpression<&str>, vars: &mut BTreeSet<String>) {
        match e {
            ast::InlineExpression::VariableReference { id } => {
                vars.insert(id.name.to_owned());
            }
            ast::InlineExpression::FunctionReference { arguments, .. } => call_vars(arguments, vars),
            ast::InlineExpression::TermReference {
                arguments: Some(arguments),
                ..
            } => call_vars(arguments, vars),
            ast::InlineExpression::Placeable { expression } => expression_vars(expression, vars),
            _ => {}
        }
    }

    fn call_vars(a: &ast::CallArguments<&str>, vars: &mut BTreeSet<String>) {
        for p in &a.positional {
            inline_vars(p, vars);
        }
        for n in &a.named {
            inline_vars(&n.value, vars);
        }
    }

    #[test]
    fn both_files_have_the_same_messages_and_variables() {
        let (en, sv) = (messages(EN), messages(SV));
        let only_en: Vec<_> = en.keys().filter(|k| !sv.contains_key(*k)).collect();
        let only_sv: Vec<_> = sv.keys().filter(|k| !en.contains_key(*k)).collect();
        assert!(only_en.is_empty(), "missing in sv.ftl: {only_en:?}");
        assert!(only_sv.is_empty(), "missing in en.ftl: {only_sv:?}");
        for (id, vars) in &en {
            assert_eq!(vars, &sv[id], "variables of {id} differ");
        }
    }

    fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                rust_files(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }

    /// The literal ids after each `needle` (a whole word: not the end of
    /// `format!(`), from the next quote to the one after; with `quoted`,
    /// the quote must follow at once.
    fn ids_after<'a>(text: &'a str, needle: &str, quoted: bool, out: &mut Vec<&'a str>) {
        for (i, _) in text.match_indices(needle) {
            if text[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let rest = &text[i + needle.len()..];
            let Some(start) = rest.find('"') else { continue };
            if quoted && start != 0 {
                continue;
            }
            let rest = &rest[start + 1..];
            if let Some(end) = rest.find('"') {
                out.push(&rest[..end]);
            }
        }
    }

    #[test]
    fn every_id_used_in_the_code_is_in_the_files() {
        let en = messages(EN);
        let mut files = Vec::new();
        rust_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
        let mut missing = Vec::new();
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap();
            let mut ids = Vec::new();
            // Built with concat! so this file's own needles are not matches.
            ids_after(&text, concat!("t", "!("), true, &mut ids);
            ids_after(&text, concat!("t_in", "!("), false, &mut ids);
            missing.extend(
                ids.into_iter()
                    .filter(|id| !en.contains_key(*id))
                    .map(|id| format!("{}: {id}", f.display())),
            );
        }
        assert!(missing.is_empty(), "ids not in en.ftl: {missing:#?}");
    }

    #[test]
    fn messages_have_no_isolation_marks() {
        for lang in [Language::En, Language::Sv] {
            let s = t_in!(lang, "locale-test-args", n = 3);
            assert!(s.contains('3') && !s.contains(['\u{2068}', '\u{2069}']), "{s:?}");
        }
    }

    #[test]
    fn swedish_plurals() {
        assert_eq!(t_in!(Language::Sv, "locale-days", n = 1), "1 dag");
        assert_eq!(t_in!(Language::Sv, "locale-days", n = 3), "3 dagar");
        assert_eq!(t_in!(Language::En, "locale-days", n = 1), "1 day");
        assert_eq!(t_in!(Language::En, "locale-days", n = 3), "3 days");
    }

    #[test]
    fn unknown_id_falls_back_to_the_id() {
        assert_eq!(tr_in(Language::Sv, "no-such-id", &[]), "no-such-id");
    }
}
