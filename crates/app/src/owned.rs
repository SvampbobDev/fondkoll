//! How much of a fund you own: the amount typed in the fund's header or in
//! Settings, as units or as money, and saving it to the settings file.

use std::path::Path;

use eframe::egui::{self, Key, RichText, Ui};
use fondkoll_core::{Currency, Isin};
use fondkoll_data::{Config, ConfigDocument, parse_units};
use fondkoll_engine::{EngineHandle, FundView};

use crate::i18n::{Language, language};
use crate::locale::{self, num_in};
use crate::theme::{GREEN, MUTED, RED};

/// What the typed number is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum AmountKind {
    #[default]
    Units,
    /// An amount in the base currency.
    Money,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AmountError {
    /// Not a positive number.
    Invalid,
    /// An amount in money, but the fund has no official price to divide by.
    NoPrice,
}

impl AmountError {
    pub(crate) fn text(self) -> String {
        match self {
            AmountError::Invalid => t!("owned-invalid"),
            AmountError::NoPrice => t!("owned-no-price"),
        }
    }
}

/// The units `text` stands for: typed as units, or as money divided by
/// `unit_price` (what one unit is worth in the base currency). Empty or
/// zero: no amount.
pub(crate) fn to_units(text: &str, kind: AmountKind, unit_price: Option<f64>) -> Result<Option<f64>, AmountError> {
    let n = parse_units(text).map_err(|_| AmountError::Invalid)?;
    match (n, kind) {
        (None, _) => Ok(None),
        (Some(u), AmountKind::Units) => Ok(Some(u)),
        // Four decimals of a unit: within a few öre, and what banks show.
        (Some(m), AmountKind::Money) => match unit_price.filter(|p| *p > 0.0) {
            Some(p) => Ok(Some((m / p * 10_000.0).round() / 10_000.0)),
            None => Err(AmountError::NoPrice),
        },
    }
}

/// Units with up to three decimals, as Avanza shows them, and no trailing
/// zeros: `13,657`, `12,4`, `100`.
pub(crate) fn units_in(lang: Language, units: f64) -> String {
    let s = num_in(lang, units, 3);
    let decimal = if lang == Language::En { '.' } else { ',' };
    match s.split_once(decimal) {
        Some((int, frac)) => {
            let frac = frac.trim_end_matches('0');
            if frac.is_empty() {
                int.to_owned()
            } else {
                format!("{int}{decimal}{frac}")
            }
        }
        None => s,
    }
}

/// What the number typed in an amount box stands for, shown beside it while
/// typing so a slip (units typed a thousand times too many) shows before
/// saving: the value of typed units (`= 22 315 kr`), or the units typed
/// money buys (`= 13,657 units`). `None` without a price or a number.
pub(crate) fn preview_in(
    lang: Language,
    text: &str,
    kind: AmountKind,
    unit_price: Option<f64>,
    ccy: Currency,
) -> Option<String> {
    let price = unit_price.filter(|p| *p > 0.0)?;
    let units = to_units(text, kind, Some(price)).ok()??;
    Some(match kind {
        AmountKind::Units => format!("= {}", locale::money_in(lang, units * price, ccy, false)),
        AmountKind::Money => format!("= {} {}", units_in(lang, units), t!("owned-kind-units")),
    })
}

/// Units as a text box shows them: every decimal kept, with the language's
/// decimal sign (`12,4` in Swedish).
pub(crate) fn units_text(lang: Language, units: f64) -> String {
    let s = units.to_string();
    if lang == Language::En { s } else { s.replace('.', ",") }
}

/// Set or remove how many units of `isin` you own in the settings file at
/// `path`, keeping the rest of the file.
pub(crate) fn write_units(path: &Path, isin: &Isin, units: Option<f64>) -> Result<Config, String> {
    let mut doc = ConfigDocument::open(path).map_err(|e| e.to_string())?;
    doc.set_units(isin, units).map_err(|e| e.to_string())?;
    doc.save().map_err(|e| e.to_string())
}

/// Save how many units of `isin` you own and give the engine the new
/// config; it takes new units without starting over.
pub(crate) fn save_units(engine: &EngineHandle, isin: &Isin, units: Option<f64>) -> Result<Config, String> {
    let path = engine
        .config()
        .path
        .clone()
        .unwrap_or_else(ConfigDocument::default_path);
    let cfg = write_units(&path, isin, units)?;
    tracing::info!(%isin, ?units, "saved how much you own");
    engine.reload(cfg.clone(), Some(format!("Config: {}", path.display())));
    Ok(cfg)
}

/// The amount line in a fund's header, and its edit row.
#[derive(Debug, Default)]
pub(crate) struct AmountEdit {
    /// The fund whose amount is being edited; `None`: not editing.
    editing: Option<Isin>,
    text: String,
    kind: AmountKind,
    error: Option<String>,
    /// Put the cursor in the box on the next frame (it was just opened).
    focus: bool,
}

impl AmountEdit {
    /// Stop editing.
    pub(crate) fn close(&mut self) {
        *self = AmountEdit::default();
    }

    /// Show `text` under the box (a save that failed).
    pub(crate) fn fail(&mut self, text: String) {
        self.error = Some(text);
    }

    /// The fund's amount line: what you own and today's gain, with a link to
    /// change it; or the edit row. Returns the units to save on Save.
    pub(crate) fn show(&mut self, ui: &mut Ui, f: &FundView) -> Option<Option<f64>> {
        if self.editing != Some(f.isin) {
            self.line(ui, f);
            return None;
        }
        let mut save = false;
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.text).desired_width(110.0));
            if std::mem::take(&mut self.focus) {
                r.request_focus();
            }
            if r.changed() {
                self.error = None;
            }
            save |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.selectable_value(&mut self.kind, AmountKind::Units, t!("owned-kind-units"));
            let money = ui.add_enabled(
                f.unit_price.is_some(),
                egui::Button::selectable(self.kind == AmountKind::Money, locale::currency_word(f.base_currency)),
            );
            if money.clicked() {
                self.kind = AmountKind::Money;
            }
            money.on_disabled_hover_text(t!("owned-no-price"));
            save |= ui.button(t!("owned-save")).clicked();
            if ui.button(t!("owned-cancel")).clicked() {
                self.close();
            }
        });
        if let Some(p) = preview_in(language(), &self.text, self.kind, f.unit_price, f.base_currency) {
            ui.label(RichText::new(p).color(MUTED));
        }
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).color(RED));
        }
        if !save || self.editing.is_none() {
            return None;
        }
        match to_units(&self.text, self.kind, f.unit_price) {
            Ok(units) => Some(units),
            Err(e) => {
                self.error = Some(e.text());
                None
            }
        }
    }

    fn line(&mut self, ui: &mut Ui, f: &FundView) {
        let lang = language();
        ui.horizontal_wrapped(|ui| {
            let Some(o) = &f.owned else {
                if ui.link(t!("owned-add")).clicked() {
                    self.open(f, None);
                }
                return;
            };
            let mut parts = vec![RichText::new(t!("owned-units", units = units_in(lang, o.units)))];
            if let Some(v) = o.value_now {
                parts.push(RichText::new(locale::money(v, f.base_currency, false)));
            }
            if let Some(g) = o.gain {
                let color = if o.stored {
                    MUTED
                } else if g.round() > 0.0 {
                    GREEN
                } else if g.round() < 0.0 {
                    RED
                } else {
                    MUTED
                };
                let gain = locale::money(g, f.base_currency, true);
                parts.push(RichText::new(t!("owned-today", gain = gain)).color(color));
            }
            for (i, p) in parts.into_iter().enumerate() {
                if i > 0 {
                    ui.label("·");
                }
                ui.label(p);
            }
            if ui.link(t!("owned-change")).clicked() {
                self.open(f, Some(o.units));
            }
        });
    }

    fn open(&mut self, f: &FundView, units: Option<f64>) {
        *self = AmountEdit {
            editing: Some(f.isin),
            text: units.map(|u| units_text(language(), u)).unwrap_or_default(),
            focus: true,
            ..AmountEdit::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;

    #[test]
    fn changing_an_amount_starts_from_every_decimal() {
        let f = crate::fund_list::tests::fund(0, "Tech", Some(0.01));
        let mut a = AmountEdit::default();
        a.open(&f, Some(11.7996));
        assert_eq!(a.text, "11.7996", "saving it unchanged keeps the amount");
    }

    #[test]
    fn the_box_says_what_the_typed_number_is_worth() {
        use fondkoll_core::Currency;
        let p = Some(1633.97);
        let sv = |text, kind| preview_in(Language::Sv, text, kind, p, Currency::SEK);
        assert_eq!(
            sv("13,657", AmountKind::Units).as_deref(),
            Some("= 22\u{a0}315\u{a0}kr")
        );
        assert_eq!(
            sv("13657", AmountKind::Units).as_deref(),
            Some("= 22\u{a0}315\u{a0}128\u{a0}kr")
        );
        let en = preview_in(Language::En, "22315,13", AmountKind::Money, p, Currency::SEK);
        assert_eq!(en.as_deref(), Some("= 13.657 units"));
        assert_eq!(sv("", AmountKind::Units), None);
        assert_eq!(sv("x", AmountKind::Units), None);
        assert_eq!(
            preview_in(Language::Sv, "5", AmountKind::Units, None, Currency::SEK),
            None
        );
    }

    #[test]
    fn money_is_turned_into_units_to_four_decimals() {
        assert_eq!(to_units("15000", AmountKind::Money, Some(1271.23)), Ok(Some(11.7996)));
    }

    #[test]
    fn units_text_uses_the_language_decimal_sign() {
        assert_eq!(units_text(Language::Sv, 12.4), "12,4");
        assert_eq!(units_text(Language::En, 12.4), "12.4");
        assert_eq!(units_text(Language::Sv, 100.0), "100");
    }

    #[test]
    fn to_units_converts_kr_at_the_unit_price() {
        assert_eq!(to_units("12,4", AmountKind::Units, None), Ok(Some(12.4)));
        assert_eq!(to_units("1271,23", AmountKind::Money, Some(1271.23)), Ok(Some(1.0)));
        assert_eq!(to_units("100", AmountKind::Money, None), Err(AmountError::NoPrice));
        assert_eq!(to_units("", AmountKind::Money, None), Ok(None));
        assert_eq!(to_units("x", AmountKind::Units, None), Err(AmountError::Invalid));
    }

    #[test]
    fn units_show_without_trailing_zeros() {
        assert_eq!(units_in(Language::Sv, 12.4), "12,4");
        assert_eq!(units_in(Language::En, 100.0), "100");
        assert_eq!(units_in(Language::En, 1234.567), "1,234.567");
        assert_eq!(
            units_in(Language::Sv, 13.657),
            "13,657",
            "three decimals, as Avanza shows units"
        );
        assert_eq!(units_in(Language::Sv, 13657.0), "13\u{a0}657");
        assert_eq!(units_in(Language::Sv, 11.79959), "11,8");
    }

    #[test]
    fn write_units_writes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fondkoll.toml");
        std::fs::write(
            &path,
            "# mine\n[[fund]]\nisin = \"SE0000709123\"\nname = \"Ny Teknik\"\n",
        )
        .unwrap();
        let isin = "SE0000709123".parse().unwrap();
        let cfg = write_units(&path, &isin, Some(12.4)).unwrap();
        assert_eq!(cfg.funds[0].units, Some(12.4));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("units = 12.4") && text.contains("# mine"), "{text}");
        let cfg = write_units(&path, &isin, None).unwrap();
        assert_eq!(cfg.funds[0].units, None);
        assert!(write_units(&path, &"SE0000538944".parse().unwrap(), Some(1.0)).is_err());
    }
}
