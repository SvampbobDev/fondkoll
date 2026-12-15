# Fondkoll user guide

What everything in the window means, from top to bottom. Hover over most numbers and column titles in the app for a
short explanation; this guide gives the longer one.

## The idea in one paragraph

A fund publishes its value (the **NAV**, net asset value) once a day, at its **valuation point**, often 16:00
Stockholm time, and you see it in the evening or the next morning. Fondkoll works out today's move before that. It
takes the fund's latest published holdings, looks up each holding's price and exchange rate now, compares them with
the prices at the fund's previous valuation point, and adds up the moves weighted by each holding's share of the fund.
When the real NAV is published, it compares the two and uses the difference to correct later estimates.

All returns in the app are measured **since the fund's previous valuation point**, not since yesterday's market
close. Green numbers are up, red are down.

## Installing

Run `fondkoll-setup-windows-x86_64.exe` from the [latest release](https://github.com/SvampbobDev/fondkoll/releases/latest).
It installs Fondkoll for your user only, without asking for administrator rights, adds it to the Start menu and to
*Installed apps*, where you can uninstall it. Uninstalling keeps your settings and history; delete
`%APPDATA%\fondkoll` (settings) and `%LOCALAPPDATA%\fondkoll` (history and logs) to remove them too. The program also
comes on its own, `fondkoll-windows-x86_64.exe`, to run from any folder without installing.

Either way, the app updates itself: when a new version is out, the status bar offers it. Windows may warn that the
program is from an unknown publisher, since it is not code-signed: choose *More info → Run anyway*.

Settings are kept in `%APPDATA%\fondkoll\fondkoll.toml`. If you used an older version with a `fondkoll.toml` next to
the program, it is moved there the first time the new version starts, and the old file is renamed
`fondkoll.toml.moved`.

## Status bar (top)

| Item | Meaning |
|---|---|
| Spinner and text | What the app is fetching right now, e.g. holdings or prices. |
| **Updated 30 s ago** | When the last update finished. |
| **next 14:32:00** | When the next update runs. While a market your funds invest in is open, updates come every *Update every* seconds (Settings → General); otherwise the app waits for the next market open or valuation point. |
| **Open: XNYS, XSTO…** | Stock exchanges trading right now that matter for your funds, by their exchange code (XSTO is Stockholm, XNYS New York, XNAS Nasdaq). **All relevant markets closed** means no holding can move until one opens. |
| **Version x available** | A new release exists. **Update** downloads and installs it, then **Restart** starts the new version. **What's new** opens the release notes. |
| **v0.x.y** | The version you are running. Click it to check for updates now. |
| **Sources** | Opens the Sources window (below). It turns amber with a count, e.g. *Sources (1 failing)*, when a data source has stopped answering. |
| **Refresh** | Update now instead of waiting. |
| **Settings** | Funds, data sources and API keys. The config file in use is shown at the bottom of the Settings window. |

### Problems (bottom)

When something goes wrong, for example a source fails or a fund's holdings cannot be found, an amber
**Problems (n)** bar appears at the bottom of the window. Open it to read the messages, newest first. The app keeps
running with the data it has.

## Overview (one row per fund)

Click a fund's name to show it in the detail below. Click a column title to sort; click again to reverse and a
third time to go back to the order set in Settings.

| Column | Meaning |
|---|---|
| **Fund** | The fund's name. |
| **Estimate** | Today's estimated move in your own currency (*Show results in*, Settings → General). This is the main number. |
| **In NAV ccy** | The same move in the currency the fund publishes its NAV in. Equal to *Estimate* when the two currencies are the same. |
| **FX** | How much of the *Estimate* comes from exchange rates rather than share prices. For example, a fund full of US shares rises in kronor when the dollar strengthens, even if the shares are flat. |
| **Coverage** | How much of the fund (by weight) has a known move right now: priced from its own or another listing, moved with a proxy, cash, or on a market that has not opened. The rest is estimated by a model (see *Modelled part*). |
| **Confidence** | High, Medium or Low: how much to trust the estimate. Hover for the score. See [Confidence](#confidence). |
| **Typical error** | How far the final estimates have been from the published NAVs lately, e.g. *±0.15%*. Shown once the fund has a track record. See [Accuracy](#accuracy-tab). |
| **Holdings** | Where the holdings came from and their date, e.g. *fi_se 2026-09-30*. *none* means no holdings were found and the fund is estimated from the proxy model. |
| **Updated** | Time of the latest estimate. |

Right after start, the funds show their last stored estimate in grey until the first update has fetched new prices,
usually within half a minute; hover over one for when it is from. A dash (**–**) instead of an estimate means there
is no estimate yet; hover over it for the reason, often *waiting for data…*.

## Fund detail

### Header

- **Name and ISIN**. The ISIN is the fund's international identification number. An amber **hedged** tag means the
  share class hedges currency risk, so the holdings' currency moves against the fund's own currency are left out.
- An amber line under the name describes a problem with this fund, if there is one.
- **The big number** is today's estimate in your currency. The line next to it repeats it in the NAV currency and
  shows the FX part, then **Coverage**, **Confidence** and **typical error**. Here the typical error is adjusted for
  today: it is larger than usual when less of the fund is priced than on a normal day.
- **Measured from Mon 14 Dec 16:00**: the previous valuation point, where today's estimate starts from zero.
- **estimate for the NAV of Tue 15 Dec 16:00**: the valuation point this estimate is for.
- **Holdings:** the kind of source (regulatory filing, issuer file, aggregator, manual file or proxy model), its id,
  the date of the holdings, the number of positions, how much of the fund the holdings list covers (**disclosed**),
  and how much of it has been matched to a tradable symbol (**mapped to symbols**). *n still to look up* means symbol
  lookups are still running, which takes a while for a new fund.
- **Last NAV:** the latest published NAV, its date and its change from the NAV before, and the source.
- **Proxy model:** a statistical fit of the fund's past daily returns against index funds or indexes, e.g.
  *QQQ β 1.05*. **β** (beta) is how strongly the fund has followed that index: 1.05 means 1.05% for each 1% move.
  **R²** (0 to 1) is how well the fit explains the fund's moves; near 1 is good. *used for the modelled part* or *fit
  too weak to use* tells whether it is used.

The detail has four tabs.

### Today tab

**The chart** shows the estimate through the day. The solid line is estimates made while the app was running. The
faded dashed line (**Backfilled from history**) is filled in afterwards from price history for times the app was not
running.

**Top contributors** lists the holdings that moved the fund most:

| Column | Meaning |
|---|---|
| **Holding** | The holding's name. Hover for its symbol. |
| **Weight** | Its share of the fund. |
| **Price** | Its price move since the previous valuation point, in its own currency. |
| **FX** | The move of its currency against the fund's NAV currency over the same time. |
| **Contrib.** | What it adds to the fund's return: weight × its combined price and FX move. These are before tuning (see [Accuracy](#accuracy-tab)), so they can add up to slightly less or more than the headline. |
| Last column | Its price signal, see [Price signals](#price-signals). |

**Currency effect**

- **Return in local prices**: the estimate as if no exchange rate had moved.
- **FX contribution**: what exchange rates add on top.
- **EUR vs SEK** (when the NAV currency differs from yours): the move of the NAV currency against your currency.
- **No FX rate for**: currencies whose rate could not be fetched. Holdings in them are counted without a currency
  move, and confidence is lowered.

**Modelled part** appears when part of the fund cannot be priced holding by holding: the weight the holdings list
does not disclose, plus holdings with no symbol.

- **Weight**: how much of the fund is modelled.
- **Modelled return** and **Contribution**: its estimated move and what it adds to the fund.
- **Method**: *regression on …* uses the proxy model from the header; *country proxies* moves each country's part
  with an index for that country (from the Mappings settings and the bundled list). **quality** is the model's R².

**Price source, Region, Currency**: the fund split by price signal, by region and by currency, each with its weight
and its contribution to today's move.

### Price signals

Every holding gets the best signal available, in this order:

| Signal | Meaning |
|---|---|
| **live** | Priced from its own listing. |
| **alt listing** | Its home market is closed, so it is priced from another listing of the same share, for example a US ADR of a Japanese company, converted to the share's currency. |
| **proxy** | Its market is closed and there is no other listing, so it is moved with an index or ETF for its country. |
| **cash** | Cash. Only its currency can move. |
| **closed** | Its market has not opened since the previous valuation point, so its price has certainly not changed. |
| **stale** | Its market has traded, but no newer price was found, so the price is assumed unchanged. Worth checking. |
| **untracked** | No symbol was found for it. It is estimated with the modelled part. |

Green signals (live, cash, closed) are exact, amber ones (alt listing, proxy) are approximations, and stale and
untracked holdings are the ones that make an estimate less reliable.

### Holdings tab

Every holding in today's estimate. Type in the filter box to search by name, symbol or ISIN, and use the drop-down to
show one signal, or **Stale or untracked** to find the holdings that need attention. The percentage beside each
choice is how much of the fund it covers. Click a column title to sort.

The columns are the same as in Top contributors, plus **Symbol** (the price symbol used, from Yahoo Finance) and
**Ccy** (the holding's currency). Hover a name for its identifier and country, and a signal for what it means. A
holding with the wrong symbol can be corrected in Settings → Mappings → Ticker overrides.

### History tab

**The chart** shows how the fund's NAV has changed over the chosen range (1M to Max), starting from 0% at the start
of the range.

- **NAV currency / SEK**: show each fund in its own NAV currency, or all converted to your currency at each day's
  exchange rate, so funds in different currencies compare fairly.
- **Compare**: add your other funds to the chart.
- **Benchmark**: add an index or ETF, drawn dashed. The choices are the fund's proxies and the benchmarks set in
  Settings → General.

Dividends paid out are not added back, so a fund that pays dividends looks worse here than its total return.

**Returns table**, one row per line in the chart:

| Column | Meaning |
|---|---|
| **1D, 1W, 1M, 3M, 6M** | Change over the last day, week and months. |
| **YTD** | Since the end of last year. |
| **1Y** | Over the last year. |
| **3Y p.a., 5Y p.a.** | Average yearly return over three or five years (annualised). Hover for the total. |
| **Max** | Since the first stored NAV. |
| **Volatility** | How much the fund swings, over the chart's range: the standard deviation of its daily returns, scaled to a year. Higher means bumpier. |
| **Max drawdown** | The largest fall from a peak to a later low within the chart's range. |

A dash means the stored history does not reach back that far.

**Past days** shows, for an earlier valuation day, how the estimate moved through the day (the line) and where it
ended (the dot), against the NAV that was later published (the white line). Use **<** and **>** or the date list to
step between days. The text above the chart gives the final estimate, the published NAV and the error in percentage
points (pp). *replayed from price history* means the day was reconstructed from price history afterwards, because
the app was not running then.

**Export CSV…** writes every fund's NAV history, intraday estimates and final estimates as three CSV files into a new
folder under Downloads.

### Accuracy tab

At every valuation point the app records a **final estimate**. When the fund publishes the NAV, the two are compared.
This tab shows how close they have been.

**The summary line**

| Term | Meaning |
|---|---|
| **days with a published NAV** | How many days could be compared. |
| **mean abs. error** | The average miss, ignoring whether the estimate was too high or too low. |
| **RMSE** | Root-mean-square error: like the average miss, but large misses count more. |
| **bias** | The average miss with its sign. Positive means the estimates have been too high, negative too low. Near zero is good. |
| **direction right** | How often the estimate got the direction (up or down) right. |
| **correlation** | How closely the estimates follow the real moves, from −1 to 1. Near 1 is good. |
| **outlier days left out** | Days that missed by more than 3 percentage points, usually because of a data error or a large change in the fund. They are left out of the statistics and the tuning. |

**The second line** explains how the track record is used:

- **n of m days replayed**: days reconstructed afterwards from 15-minute or hourly price history with today's
  holdings, because the app was not running then. They let a new fund get a track record straight away, but they
  are less exact than days the app followed live.
- **tracking error ±x%**: the recent typical miss, with recent days weighing more. This is the *Typical error* in the
  overview. *n% of a typical day's move* compares it with how much the fund usually moves in a day; that ratio feeds
  the confidence score.
- **whole estimate tuned ×1.03**: the estimates have been consistently a little too small or too large, so they are
  scaled by this factor. This mostly corrects for holdings that have changed since the holdings list was published.
- **modelled part tuned ×0.9**: the same correction for the modelled part only.

**The charts**: the upper chart shows the final estimate (green) and the published NAV change (grey) for each day.
The lower chart shows the error per day (estimate minus NAV) as amber bars, faded for replayed days. The dashed lines
mark ± the tracking error.

**The table** lists the last ten days: the estimate, the NAV change, the error and the confidence at the time.
*pending* means the NAV is not published yet. *no NAV* means the fund published none that day (a holiday for the fund,
for example); its move is then included in the next day's NAV, and that row says *incl.* the skipped day.

**Valuation point** (above the summary): once a week the app tests which valuation point fits the fund. It replays the
fund's past days (as far back as 15-minute price history goes, about eight weeks) at several settings, each with and
without the 16:00 London FX fixing, and compares each with the published NAVs:

- *16:00* in the fund's time zone: everything priced at 16:00;
- *close 18:00*: European markets at their close, US markets partway through their day;
- *close 23:00*: every market at its close, including the US;
- the fund's current setting, if it is none of these.

The line says whether another setting fits clearly better. If one does, **Use it** saves it in the fund's settings; the
fund's past estimates are then deleted and replayed with the new setting, which takes a minute. *Valuation points
tested* opens the full table:

| Column | Meaning |
|---|---|
| **Valuation point**, **FX** | The setting tested. *FX at the valuation point* converts currencies at the same moment as the prices. |
| **R²** | How much of the published NAV moves the replayed estimates follow, from 0 (none) to 1 (all). It ignores the estimate's scale, so holdings that have changed since the holdings list affect every setting alike. |
| **RMSE** | The replayed estimates' typical miss, before tuning. |

A setting is suggested when it reaches an R² of at least 0.3, beats the current one by at least 0.1, and was tested on
at least 20 days. Days where any setting misses by more than 3 percentage points are left out for all of them.

## Confidence

Confidence is a score from 0 to 1 (hover the label to see it): **High** from 0.75, **Medium** from 0.5, **Low**
below. It starts from how much of the fund is explained and is lowered by:

- weight that is modelled rather than priced, more so when the model fits poorly;
- holdings priced through proxies or other listings rather than their own price;
- old holdings: a holdings list a year old counts about 60% as much as a fresh one;
- a missing exchange rate;
- a poor track record: when the typical error is half a typical day's move, the score is halved.

The last point is relative to how much the fund moves, so a volatile fund is not marked down for errors that are
small next to its daily swings.

## Sources window

Opened from **Sources** in the status bar. One row per data source and what it is used for, counted since the app
started.

| Column | Meaning |
|---|---|
| **Used for** | Holdings, NAVs, Symbols (matching holdings to price symbols), Prices or FX. |
| **Source** | Which service, e.g. yahoo, avanza, fi_se, openfigi. |
| **State** | **OK**, **rate limited** (the service asked the app to slow down; it waits and retries) or **failing**. |
| **Last answer** | When it last answered. |
| **Calls / Failed** | Requests made and how many failed. |
| **Last failure** | When and why it last failed. Hover for the whole message. |

"Not covered" and "not found" count as answers: a source that does not have a particular fund is working normally.

**Open log folder** opens the folder with the app's log files, one a day, the last week kept. They record what the
app fetched and what went wrong, and are the place to look, or to send along, when something does not work. They
contain no API keys.

## Settings

Changes take effect when you click **Save and apply**; they are written to your config file and the app restarts its
updates with them. **Discard changes** goes back to what is saved, and **Show file** opens the folder with the config
file.

### Funds

Your funds, with their ISIN, NAV currency and valuation point. **↑** and **↓** change the order (the overview uses
it unless you sort by a column), **Edit** changes a fund and **Remove** takes it out.

**Add a fund**: search Avanza by name or ISIN and pick the fund to fill in its details, or click **Enter manually**.
The fund editor has:

| Field | Meaning |
|---|---|
| **ISIN, Name** | The fund's identification number and the name shown in the app. |
| **NAV currency** | The currency the fund publishes its NAV in. *base currency* means the same as yours. |
| **Valuation point** | When the fund values its holdings. *16:00 Europe/Stockholm* prices everything at 16:00 Stockholm time. *close 23:00 Europe/Stockholm* uses each market's last closing price before 23:00, which suits funds that value at the close. The fund's prospectus states which applies; the Accuracy tab tests which fits the published NAVs. |
| **Currency hedged** | Tick if the share class hedges currency risk; the holdings' currency moves are then left out. |

Under **Advanced**:

| Field | Meaning |
|---|---|
| **Calendar** | The exchange whose holidays decide the fund's valuation days, e.g. XSTO for Stockholm. Normally worked out from the time zone. |
| **FX fixing** | When the fund converts foreign holdings to its own currency, if it uses a daily fixing such as 16:00 London. |
| **Holdings sources, NAV sources** | Which sources to try for this fund, in order, instead of the defaults. |
| **Proxies** | Index funds or indexes for the proxy model, e.g. QQQ for a technology fund. Default ACWI (a world index fund). |
| **Source keys** | The fund's id at a source, when the app cannot find it by ISIN, e.g. `avanza=363` or the iShares product page URL. |

### General

| Setting | Meaning |
|---|---|
| **Show results in** | Your currency: the *Estimate* column and the big number are in it. |
| **Update every** | Seconds between updates while a relevant market is open. |
| **Benchmarks** | Extra indexes or ETFs (Yahoo symbols such as ^OMX or ^GSPC) to compare with in the History tab. |
| **Alert when an estimate moves** | A desktop notification, once per fund and day, when the estimate moves at least this much. |
| **Alert when a NAV differs** | A desktop notification when a published NAV differs at least this much from the final estimate. |
| **Data folder** | Where the database is kept. Changing it starts from an empty history. |
| **Holdings files, NAV files** | Folders for your own holdings and NAV files (the *manual* sources). |

### Sources

The default order in which sources are tried for holdings and NAVs, until one has the fund:

| Holdings source | What it is |
|---|---|
| **fi_se** | Finansinspektionen's quarterly filings, for Swedish funds. |
| **sec_nport** | SEC N-PORT filings, for US funds. Needs the SEC contact in API keys. |
| **ishares** | Holdings files from iShares, for US iShares ETFs. |
| **manual** | Your own file, `<ISIN>.toml`, in the holdings folder. |
| **avanza** | The top holdings and country mix from Avanza. |
| **proxy** | No holdings: the fund is estimated from its proxy model only. |

| NAV source | What it is |
|---|---|
| **avanza** | Funds sold in Sweden. |
| **yahoo** | Yahoo Finance. `yahoo:SYMBOL` pins a symbol. |
| **manual** | Your own file, `<ISIN>.csv`, in the NAV folder. |
| **eodhd** | EODHD, a paid service. Needs the EODHD key. |

Swedish funds disclose their holdings quarterly, so the holdings can be up to a few months old. That is the main
reason estimates miss, and what the tuning in the Accuracy tab corrects for.

### Mappings

Corrections for when the automatic lookups are not good enough. Each row is a key and a value; **Add** adds a row.

- **Country proxies**: which index to move a country's holdings with while its market is closed, and for the modelled
  part. Key: a country code such as SE, or *default*. Value: one or more symbols, tried in order.
- **Alternative listings**: another listing to price a share with while its home market is closed. Key: the share's
  ISIN. Value: the other listing's symbol, e.g. TM for Toyota in New York.
- **Ticker overrides**: the symbol to use when the app picked the wrong one for a holding. Key: the holding's ISIN,
  CUSIP, SEDOL or FIGI. Value: a Yahoo symbol, e.g. 2330.TW.

### API keys

All optional. If an environment variable is set, it is used instead of a value saved here. Saved values are kept in
Windows Credential Manager (under *fondkoll*), not in the config file; a key written into the file by hand is moved
there the next time the app starts. Only a config file opened with `--config` keeps its keys in the file.

- **OpenFIGI API key**: faster symbol lookups for funds with many holdings.
- **SEC contact**: your name and email. The SEC requires programs to identify themselves; only needed for the
  sec_nport source.
- **EODHD API key**: for the paid eodhd NAV source.

## Words used in the app

| Word | Meaning |
|---|---|
| **NAV** | Net asset value: the fund's official price per unit, published once per valuation day. |
| **Valuation point** | The moment the fund values its holdings for the NAV. |
| **ISIN** | The 12-character international identification number of a fund or share. |
| **Base currency** | Your own currency (*Show results in*). |
| **NAV currency** | The currency the fund's NAV is published in. |
| **FX** | Foreign exchange: exchange rates. |
| **Proxy** | An index or ETF used to stand in for something that has no price right now. |
| **ADR** | American Depositary Receipt: a US listing of a foreign share. |
| **Final estimate** | The estimate at the valuation point, compared with the NAV afterwards. |
| **Tracking error** | The typical miss of the final estimates, recent days weighing more. |
| **pp** | Percentage points: the difference between two percentages. |
| **Replayed** | Reconstructed afterwards from price history, for a time the app was not running. |
| **Backfilled** | Filled into today's chart afterwards from price history. |

The estimates are not the funds' official values and are not investment advice.
