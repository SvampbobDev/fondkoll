# Fondkoll

A desktop app that estimates how much a mutual fund has moved today, before the fund publishes its NAV.

Website: https://fondkoll.byeric.me/

It reads each fund's holdings, prices them with live market data and exchange rates, and adds up the move since the
fund's last valuation. When the official NAV comes out, it compares the two and uses the difference to tune later
estimates.

## Features

- **Live estimates** for each fund, in the fund's currency and in your own, split into price and currency effects.
- **Contributors**: which holdings moved the fund most today.
- **Confidence and typical error**: how much of the fund is priced right now and how far off past estimates were.
- **History**: NAV charts from one month to ten years, compared with other funds, with returns, volatility and
  drawdown, and past days' intraday estimates against the NAV that was published.
- **Accuracy**: every day's final estimate against the published NAV.
- **Settings window** to add funds (with search), choose data sources and enter API keys.
- **Updates**: the app checks for new releases and installs one when you click Update.

Holdings come from Finansinspektionen (Swedish funds), SEC N-PORT filings and iShares (US funds), Avanza or your own
files. Prices and FX come from Yahoo Finance; NAVs from Avanza, Yahoo or your own files. Funds without holdings are
estimated from a regression on index ETFs.

## Getting started

1. Download the installer, `fondkoll-setup-windows-x86_64.exe`, from the
   [latest release](https://github.com/SvampbobDev/fondkoll/releases/latest) and run it. It installs for your user
   only, without administrator rights. Or download `fondkoll-windows-x86_64.exe`, the program on its own, and run it
   from any folder.
2. Open **Settings → Funds → Add a fund**, search for a fund and save. The settings are stored in
   `%APPDATA%\fondkoll\fondkoll.toml`.

[docs/USER_GUIDE.md](docs/USER_GUIDE.md) explains every number, chart and setting in the window.

You can also write the config file yourself: [config/fondkoll.example.toml](config/fondkoll.example.toml) documents
every setting. Its place is `%APPDATA%\fondkoll\fondkoll.toml`; `--config <path>` or the `FONDKOLL_CONFIG`
environment variable use another file, e.g. for development. Older versions also read a `fondkoll.toml` next to the
program; one found there is moved to `%APPDATA%\fondkoll` once, and the old file renamed to `fondkoll.toml.moved`.

API keys are optional and are read from environment variables, or saved from Settings into Windows Credential
Manager (not the config file). SEC filings need a User-Agent with
your contact details, as SEC requires; set it in Settings or with `FONDKOLL_SEC_UA`.

## Building from source

Requires Rust 1.95 or later.

```powershell
cargo build --release --bin fondkoll   # target\release\fondkoll.exe
cargo run --release -- --once          # one update printed to the console, then exit
cargo run --release -- --export out    # stored NAVs, intraday estimates and finals as CSV in out/
cargo test --workspace
```

[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains how the code fits together, and
[docs/ROADMAP.md](docs/ROADMAP.md) lists planned improvements.

## Releases

Publish a release on GitHub with a tag like `v0.2.0`. The [Release workflow](.github/workflows/release.yml) builds that
version, runs the tests and attaches the program to the release. Installed copies then offer the update.

Every push and pull request is checked by the [CI workflow](.github/workflows/ci.yml), and the
[Live sources workflow](.github/workflows/live.yml) tests the data sources every Monday.

The website is plain HTML and CSS in [site/](site/). The [Pages workflow](.github/workflows/pages.yml) publishes it
whenever it changes on `master`.

## Disclaimer

Fondkoll's figures are estimates, not the funds' official values, and are not investment advice. Yahoo Finance and
Avanza data come from unofficial endpoints that can change or stop working at any time; check their terms before
relying on them.

## License

[MIT](LICENSE)
