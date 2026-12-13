//! Finding a fund to add: Avanza's search, then its fund guide for the ISIN,
//! currency and country mix. Requests run on a short-lived background thread
//! so the window never waits on the network.

use std::sync::{Arc, Mutex};

use eframe::egui;
use fondkoll_core::CountryCode;
use fondkoll_data::FundEntry;
use fondkoll_data::avanza::{AvanzaClient, FundGuide, FundHit};
use fondkoll_data::http::{BROWSER_USER_AGENT, client};

#[derive(Debug, Default)]
pub struct LookupState {
    pub busy: bool,
    pub hits: Vec<FundHit>,
    /// A fund picked from the hits, ready to edit.
    pub picked: Option<FundEntry>,
    /// Why the suggested valuation point was chosen.
    pub note: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Lookup {
    pub state: Arc<Mutex<LookupState>>,
}

impl Lookup {
    pub fn search(&self, ctx: &egui::Context, query: String) {
        self.run(ctx, move |avanza, state| async move {
            let hits = avanza.search_funds(&query).await;
            let mut s = state.lock().expect("lookup lock");
            match hits {
                Ok(h) if h.is_empty() => s.error = Some(format!("No funds on Avanza match \"{query}\".")),
                Ok(h) => s.hits = h,
                Err(e) => s.error = Some(format!("Search failed: {e}")),
            }
        });
    }

    pub fn pick(&self, ctx: &egui::Context, hit: FundHit) {
        self.run(ctx, move |avanza, state| async move {
            let guide = avanza.guide(&hit.id).await;
            let mut s = state.lock().expect("lookup lock");
            match guide {
                Ok(g) if g.isin.is_some() => {
                    let (entry, note) = suggest(&g, &hit.name);
                    s.picked = Some(entry);
                    s.note = Some(note);
                }
                Ok(_) => s.error = Some(format!("Avanza gives no ISIN for {}.", hit.name)),
                Err(e) => s.error = Some(format!("Could not read the fund guide: {e}")),
            }
        });
    }

    fn run<F, Fut>(&self, ctx: &egui::Context, job: F)
    where
        F: FnOnce(AvanzaClient, Arc<Mutex<LookupState>>) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()>,
    {
        {
            let mut s = self.state.lock().expect("lookup lock");
            if s.busy {
                return;
            }
            s.busy = true;
            s.error = None;
        }
        let state = self.state.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())
                .and_then(|rt| {
                    let http = client(BROWSER_USER_AGENT).map_err(|e| e.to_string())?;
                    rt.block_on(job(AvanzaClient::new(http), state.clone()));
                    Ok(())
                });
            let mut s = state.lock().expect("lookup lock");
            if let Err(e) = result {
                s.error = Some(e);
            }
            s.busy = false;
            drop(s);
            ctx.request_repaint();
        });
    }
}

/// A fund entry from its guide, with a suggested valuation point.
fn suggest(g: &FundGuide, fallback_name: &str) -> (FundEntry, String) {
    let isin = g.isin.clone().unwrap_or_default();
    let (vp, note) = valuation_point(&isin, &g.country_weights());
    let entry = FundEntry {
        name: g.name.clone().unwrap_or_else(|| fallback_name.to_owned()),
        nav_currency: g.currency().map(|c| c.to_string()).unwrap_or_default(),
        valuation_point: vp,
        isin,
        ..FundEntry::default()
    };
    (entry, note)
}

/// Guess the valuation point from where the fund is domiciled and where it
/// invests. Funds priced in Europe that hold mostly American shares are in
/// practice valued at the US close; others at a mid-afternoon snapshot.
pub fn valuation_point(isin: &str, countries: &[(CountryCode, f64)]) -> (String, String) {
    let domicile = isin.get(..2).unwrap_or("");
    if domicile == "US" {
        return (
            "16:00 America/New_York".into(),
            "US funds are valued at the New York close.".into(),
        );
    }
    let tz = match domicile {
        "FI" => "Europe/Helsinki",
        "NO" => "Europe/Oslo",
        "DK" => "Europe/Copenhagen",
        "LU" => "Europe/Luxembourg",
        "IE" => "Europe/Dublin",
        "GB" => "Europe/London",
        "DE" => "Europe/Berlin",
        "FR" => "Europe/Paris",
        "NL" => "Europe/Amsterdam",
        _ => "Europe/Stockholm",
    };
    let americas: f64 = countries
        .iter()
        .filter(|(c, _)| matches!(c.as_str(), "US" | "CA" | "BR" | "MX" | "CL" | "PE" | "CO" | "AR"))
        .map(|(_, w)| w)
        .sum();
    if americas >= 0.4 {
        (
            format!("close 23:00 {tz}"),
            format!(
                "{:.0}% in the Americas: suggested pricing at each market's close (after the US close). \
                 If the proxy model shows an R² near 0 after adding, try \"16:00 {tz}\".",
                americas * 100.0
            ),
        )
    } else {
        (
            format!("16:00 {tz}"),
            format!(
                "Mostly outside the Americas: suggested a 16:00 snapshot. If the proxy model shows an R² \
                 near 0 after adding, try \"close 23:00 {tz}\"."
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(s: &str) -> CountryCode {
        s.parse().unwrap()
    }

    #[test]
    fn valuation_point_guesses() {
        let us_heavy = [(c("US"), 0.9), (c("TW"), 0.06)];
        assert_eq!(
            valuation_point("SE0000538944", &us_heavy).0,
            "close 23:00 Europe/Stockholm"
        );
        assert_eq!(
            valuation_point("SE0003299999", &[(c("SE"), 0.3), (c("US"), 0.35)]).0,
            "16:00 Europe/Stockholm"
        );
        assert_eq!(
            valuation_point("LU0099574567", &us_heavy).0,
            "close 23:00 Europe/Luxembourg"
        );
        assert_eq!(valuation_point("US3998741066", &[]).0, "16:00 America/New_York");
        // Every suggestion parses.
        for isin in ["SE0000538944", "FI0008800000", "IE00B4L5Y983", "XX0000000000"] {
            for w in [&us_heavy[..], &[]] {
                let (vp, _) = valuation_point(isin, w);
                vp.parse::<fondkoll_core::ValuationPoint>().unwrap();
            }
        }
    }
}
