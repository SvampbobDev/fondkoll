# Fondkoll user guide

What everything in the window means, from top to bottom. Hover over most numbers and column titles in the app for a
short explanation; this guide gives the longer one. The window is in English or Swedish (Settings → General →
**Language**); this guide uses the English words.

## The idea in one paragraph

A fund publishes its **official price** (its NAV, net asset value) once a day, at its **valuation point**, often 16:00
Stockholm time, and you see it in the evening or the next morning. Fondkoll works out today's move before that. It
takes the fund's latest published holdings, looks up each holding's price and exchange rate now, compares them with
the prices when the last official price was set, and adds up the moves weighted by each holding's share of the fund.
When the official price comes out, it compares the two and uses the difference to correct later estimates.

All moves in the app are measured **since the fund's last official price**, not since yesterday's market close.
Green numbers are up, red are down.

## Installing

Run `fondkoll-setup-windows-x86_64.exe` from the [latest release](https://github.com/SvampbobDev/fondkoll/releases/latest).
It installs Fondkoll for your user only, without asking for administrator rights, adds it to the Start menu and to
*Installed apps*, where you can uninstall it. Uninstalling keeps your settings and history; delete
`%APPDATA%\fondkoll` (settings) and `%LOCALAPPDATA%\fondkoll` (history and logs) to remove them too. The program also
comes on its own, `fondkoll-windows-x86_64.exe`, to run from any folder without installing.

Either way, the app updates itself: when a new version is out, the top bar offers it. Windows may warn that the
program is from an unknown publisher, since it is not code-signed: choose *More info → Run anyway*.

Settings are kept in `%APPDATA%\fondkoll\fondkoll.toml`. If you used an older version with a `fondkoll.toml` next to
the program, it is moved there the first time the new version starts, and the old file is renamed
`fondkoll.toml.moved`.

## Your first fund

With no funds yet, the window asks **Which fund do you own?** Type part of the fund's name, for example *Robur
Technology*; the search starts by itself when you stop typing (or press Enter) and lists matching funds from Avanza.
Click yours: it is added and saved, appears in the fund list, and its first estimate comes with the next update,
usually within half a minute. Fondkoll picks where its holdings and official price come from and when its price is
set; you can change that later in **Settings → Funds**. A fund Avanza does not list can be added by ISIN there:
click **Not on Avanza? Add it by ISIN in Settings**.

## What you own

Tell Fondkoll how much you own of a fund and it shows what today's move means in money. Under the fund's headline,
click **Add how much you own**, type a number and choose **units** (*antal andelar* at your bank) or **kr** (the
value your bank shows), then **Save**. An amount in kr is turned into units at the fund's latest official price and
today's exchange rate, so afterwards it follows the price by itself; change it only when you buy or sell. Until a
new fund's first official price is in, only units can be entered. Leave the box empty (or type 0) to remove the
amount. The same field is in **Settings → Funds** when you edit a fund.

While you type, the box shows what the number stands for: *= 22 315 kr* for units, or how many units an amount in kr
buys. Compare it with your bank before you save. Banks such as Avanza write units with three decimals after a comma:
*13,657 andelar* is just under fourteen units, so type it with the comma. Fondkoll shows units the same way.
One comma or point is always a decimal sign. Spaces between thousands are fine, and so are thousands marks that
cannot be decimals: `1,234.5`, `1.234,5` and `1,234,567` are read as you mean them.

The header then reads *You own 12,4 units · 15 760 kr · +233 kr today*: the units, what they are worth now (the
last official price moved by today's estimate) and today's gain or loss. Each fund's row in the list shows the gain
under its percent, and **Your funds today** at the top of the list adds them up, with the change in percent of what
those funds were worth at their last official price. *2 of 3 funds* under it means some funds you own have no
estimate yet, or no exchange rate yet, and are left out. While the estimates are saved ones from earlier (grey), the
money is grey too.

Between the time a fund's price is set and the time it is published (often overnight), the value is worked out from
the previous official price, so it is off by that day's move until the new price comes out.

The amounts are saved in your settings file (`units = 12.4` on the fund), so sharing that file shows how much you
own.

## Top bar

| Item | Meaning |
|---|---|
| **Updated 30 seconds ago** | When the last update finished. A spinner before it means an update is running. Hover for what the app is fetching right now, when the next update runs, and which stock exchanges that matter for your funds are open, by their exchange code (XSTO is Stockholm, XNYS New York, XNAS Nasdaq). While one is open, updates come every *Update every* seconds (Settings → General); otherwise the app waits for the next market open or valuation point. **No markets the funds trade on are open** means no holding can move until one opens. |
| **Version x available** | A new release exists. **Update** downloads and installs it, then **Restart** starts the new version. **What's new** opens the release notes. |
| **⚠ 2** | Appears when something went wrong, with the number of problems. Click it to read them (below). |
| **Dot** | The data sources: green while all of them answer, amber when one has stopped. Click it for the Data sources window (below). |
| **v0.x.y** | The version you are running. Click it to check for updates now. |
| **Add fund** | Opens the same fund search as above in a small window. Picking a fund you already have selects it. |
| **Refresh** | Update now instead of waiting. |
| **Settings** | Funds, data sources and API keys. The config file in use is shown at the bottom of the Settings window. |

### Problems

When something goes wrong, for example a source fails or a fund's holdings cannot be found, an amber **⚠** mark with
a count appears in the top bar. Click it to read the messages, newest first. The app keeps running with the data it
has. These messages, and the names of the data sources, are in English in both languages.

## Fund list (left)

One row per fund: its name, **today's estimated move** in your own currency (*Show results in*, Settings → General),
and under it **how sure** the estimate is: *Quite sure*, *Fairly sure* or *Unsure* (see [How sure](#how-sure)).
Click a fund to show it on the right. **Sort** above the list orders the funds in your order (as in Settings), by
today's move (highest first) or by name. Drag the list's edge to make it wider or narrower.

Right after start, the funds show their last saved estimate in grey, marked *Updating…*, until the first update has
fetched new prices, usually within half a minute; hover over one for when it is from. A dash (**–**) instead of an
estimate means there is no estimate yet; hover over it for the reason, often *Waiting for data…*.

## Fund detail

### Header

The header says what the estimate means in plain sentences:

- **The big number** is today's estimated move in your currency, followed by a sentence such as *Up since
  yesterday's official price.* An amber **Currency-hedged** tag means the share class hedges currency risk, so the
  holdings' currency moves against the fund's own currency are left out.
- **How sure** (*Quite sure*, *Fairly sure*, *Unsure*), then *On most days the official price ends up within 0.4% of
  this*: the typical error, larger than usual when less of the fund can be priced right now.
- **When the official price is set**: *Today's official price is set at 16:00 and usually comes out in the evening*,
  or the day of the next one.
- **In USD: −0.48%; the exchange rate adds −0.16%**: shown when the fund's official price is in another currency than
  yours. It gives the move in the fund's own currency and how much of your move comes from the exchange rate. A fund
  full of US shares rises in kronor when the dollar strengthens, even if the shares are flat.
- **Last official price**: the latest one published, its date and its change from the one before.
- **You own …**: how much of the fund you own, its value and today's gain, with **Change**; or **Add how much you
  own**. See [What you own](#what-you-own).
- An amber line describes a problem with this fund, if there is one.

**How is this worked out?** opens the details:

- **Measured from** the time the last official price was set, where today's estimate starts from zero, and **an
  estimate of the official price set** at the next valuation point.
- **Updated at**: the time of the latest estimate.
- **Priced live** (coverage): how much of the fund by weight has a known move right now: priced from its own or
  another listing, moved with an index, cash, or on a market that has not opened. The rest is estimated (see
  *Estimated part* below).
- **Confidence score**, from 0 to 1, behind *Quite sure*, *Fairly sure* and *Unsure*.
- **Typical error** (today's, scaled by how complete today's data is) and **tracking error** (the recent error of
  final estimates against the official prices, without today's adjustment). See [How accurate](#how-accurate-tab).
- **Holdings**: the kind of source (regulatory filing, fund company file, broker data, your own file or index model),
  its id, the date of the holdings, the number of positions, how much of the fund the holdings list covers
  (**disclosed**), and how much of it has been matched to market symbols. *n still to look up* means symbol lookups
  are still running, which takes a while for a new fund.
  *largest holdings re-weighted from avanza as of …* means the filing's largest holdings carry Avanza's newer weights
  (see [Data sources](#data-sources)).
- **Last official price exactly**, with all its decimals, and its source.
- **Index model**: a statistical fit of the fund's past daily moves against index funds or indexes, e.g. *QQQ β
  1.05*. **β** (beta) is how strongly the fund has followed that index: 1.05 means 1.05% for each 1% move. **R²** (0
  to 1) is how well the fit explains the fund's moves; near 1 is good. *used for the estimated part* or *fit too weak
  to use* tells whether it is used.
- The fund's **ISIN**, its international identification number.

The detail has four tabs.

### Charts

Every chart works the same way:

- **Ctrl + scroll** (or pinch on a touchpad) zooms in and out along time, around the pointer. The plain scroll wheel
  scrolls the tab as usual; the first time it turns over a chart, a hint says how to zoom.
- **Drag** sideways to move along time. Zooming and moving stop at the ends of the data.
- **Double-click** the chart, or click **Reset** in its top right corner, to see all of it again. Picking another
  fund, range or day also starts unzoomed.
- **Hover** near a point to see its time or date and every line's value there. The up/down scale fits the lines you
  can see.
- The two How accurate charts zoom, move and hover together.

### Today tab

**The chart** shows the estimate through the day, from the last valuation point to the next one; a faint line at
the right marks when the next official price is set. The bright line is estimates made while the app was running.
The lighter line is filled in afterwards from price history for times the app was not running (hover over it: it
says **Filled in from earlier prices**). The dot is the latest estimate, with its value beside it.

**What moved it most** lists the holdings that moved the fund most:

| Column | Meaning |
|---|---|
| **Holding** | The holding's name. Hover for its symbol. |
| **Share of fund** | Its weight in the fund. |
| **Price today** | Its price move since the last official price, in its own currency. |
| **Currency** | The move of its currency against the currency of the fund's official price over the same time. |
| **Effect on the fund** | What it adds to the fund's move: share × its combined price and currency move. These are before tuning (see [How accurate](#how-accurate-tab)), so they can add up to slightly less or more than the headline. |
| Last column | Where its price comes from, see [Where the price comes from](#where-the-price-comes-from). |

**What today's move is made of** below the chart opens the breakdowns:

- **Currency effect**: **Move in local prices** (the estimate as if no exchange rate had moved), **What exchange rates
  added** on top, the fund's currency against yours (when they differ), and **No exchange rate for**: currencies
  whose rate could not be fetched. Holdings in them are counted without a currency move, and the estimate is less
  sure.
- **Estimated part**, when part of the fund cannot be priced holding by holding: the weight the holdings list does not
  disclose, plus holdings with no symbol. It shows that **share of the fund**, its **estimated move**, its **effect on
  the fund**, and the **method**: *regression on …* uses the index model from the header; *country proxies* moves each
  country's part with an index for that country (Settings → Symbol mappings → Country indexes, and the bundled list).
  **quality** is the model's R².
- **Where the price comes from, Region, Currency**: the fund split each of these ways, with each part's weight and its
  effect on today's move.

### Where the price comes from

Every holding gets the best price available, in this order:

| Label | Meaning |
|---|---|
| **Live** | Priced from its own listing. |
| **Other listing** | Its home market is closed, so it is priced from another listing of the same share, for example a US ADR of a Japanese company, converted to the share's currency. |
| **From an index** | Its market is closed and there is no other listing, so it is moved with an index or ETF for its country. |
| **Cash** | Cash. Only its currency can move. |
| **Market closed** | Its market has not opened since the last official price, so its price has certainly not changed. |
| **Old price** | Its market has traded, but no newer price was found, so the price is assumed unchanged. Worth checking. |
| **Not tracked** | No symbol was found for it. It is estimated with the estimated part. |

Green labels (Live, Cash, Market closed) are exact, amber ones (Other listing, From an index) are approximations, and
holdings with an old price or not tracked are the ones that make an estimate less sure.

### What it owns tab

Every holding in today's estimate. Type in the filter box to search by name, symbol or ISIN, and use the drop-down to
show one kind of price, or **Old price or not tracked** to find the holdings that need attention. The percentage
beside each choice is how much of the fund it covers. Click a column title to sort.

The columns are the same as in *What moved it most*, plus **Symbol** (the price symbol used, from Yahoo Finance) and
**Trades in** (the holding's currency). Hover a name for its identifier and country, and a price label for what it
means. A holding with the wrong symbol can be corrected in Settings → Symbol mappings → Symbol overrides.

### History tab

**The chart** shows how the fund's official price has changed over the chosen range (1M to Max), starting from 0% at
the start of the range.

- **Fund's currency / SEK**: show each fund in the currency of its official price, or all converted to your currency
  at each day's exchange rate, so funds in different currencies compare fairly.
- **Compare**: add your other funds to the chart.
- **Benchmark**: add an index or ETF, drawn dashed. The choices are the fund's index model and the benchmarks set in
  Settings → General.

Dividends paid out are not added back, so a fund that pays dividends looks worse here than its total return.

**Returns table**, one row per line in the chart:

| Column | Meaning |
|---|---|
| **1D, 1W, 1M, 3M, 6M** | Change over the last day, week and months. |
| **YTD** | Since the end of last year. |
| **1Y** | Over the last year. |
| **3Y p.a., 5Y p.a.** | Average yearly return over three or five years. Hover for the total. |
| **Max** | Since the first stored official price. |
| **Volatility** | How much the fund swings, over the chart's range: the standard deviation of its daily moves, scaled to a year. Higher means bumpier. |
| **Largest fall** | The largest fall from a peak to a later low within the chart's range. |

A dash means the stored history does not reach back that far.

**Past days** shows, for an earlier valuation day, how the estimate moved through the day (the line) and where it
ended (the dot), against the official price that was later published (the white line). Use **<** and **>** or the
date list to step between days. The text above the chart gives the estimate at the valuation point, the official
price and the difference. *replayed from price history* means the day was worked out afterwards from price history,
because the app was not running then.

**Export CSV…** writes every fund's official prices, intraday estimates and final estimates as three CSV files into a
new folder under Downloads.

### How accurate tab

At every valuation point the app saves a **final estimate**. When the fund publishes its official price, the two are
compared. The tab opens with one sentence, for example *Over the last 64 days the estimate was within 0.24% of the
official price on a typical day, and got the direction right 95% of the time.*

When another valuation point fits the fund clearly better (see below), a line suggests it and **Use it** saves it in
the fund's settings; the fund's estimates so far are then deleted and its past days worked out again with the new
setting, which takes a minute.

**The charts**: the upper chart shows the final estimate (green) and the official price's move (grey) for each day.
The lower chart shows the difference per day (estimate minus official price) as amber bars, faded for replayed days.
The dashed lines mark ± the typical error.

**The table** lists the last ten days: the estimate, the official price's move, the difference and how sure the
estimate was. *waiting* means the official price is not published yet. *none published* means the fund published none
that day (a holiday for the fund, for example); its move is then counted in the next day's official price, and that
row says *incl.* the skipped day.

**How is this worked out?** opens the statistics:

| Term | Meaning |
|---|---|
| **days with an official price** | How many days could be compared. |
| **mean abs. error** | The average miss, ignoring whether the estimate was too high or too low. |
| **RMSE** | Root-mean-square error: like the average miss, but large misses count more. |
| **bias** | The average miss with its sign. Positive means the estimates have been too high, negative too low. Near zero is good. |
| **direction right** | How often the estimate got the direction (up or down) right. |
| **correlation** | How closely the estimates follow the real moves, from −1 to 1. Near 1 is good. |
| **outlier days left out** | Days that missed by more than 3 percentage points, usually because of a data error or a large change in the fund. They are left out of the statistics and the tuning. |

Under it:

- **n of m days replayed**: days worked out afterwards from 15-minute or hourly prices with today's holdings, because
  the app was not running then. They let a new fund get a track record straight away, but they are less exact than
  days the app followed live.
- **Tracking error ±x%**: the recent typical miss, with recent days weighing more. *n% of a typical day's move*
  compares it with how much the fund usually moves in a day; that ratio feeds into how sure the estimate is.
- **The whole estimate is tuned ×1.03**: the estimates have been consistently a little too small or too large, so they
  are scaled by this factor. This mostly corrects for holdings that have changed since the holdings list was
  published.
- **The estimated part is tuned ×0.9**: the same correction for the estimated part only.

**Valuation points tested**: once a week the app tests which valuation point fits the fund. It replays the fund's past
days (as far back as 15-minute price history goes, about eight weeks) at several settings, each with and without the
16:00 London exchange rate fixing, and compares each with the official prices:

- *16:00* in the fund's time zone: everything priced at 16:00;
- *close 18:00*: European markets at their close, US markets partway through their day;
- *close 23:00*: every market at its close, including the US;
- the fund's current setting, if it is none of these.

| Column | Meaning |
|---|---|
| **Valuation point**, **Exchange rate** | The setting tested. *at the valuation point* converts currencies at the same moment as the prices. |
| **R²** | How much of the official price's moves the replayed estimates follow, from 0 (none) to 1 (all). It ignores the estimate's scale, so holdings that have changed since the holdings list affect every setting alike. |
| **RMSE** | The replayed estimates' typical miss, before tuning. |

A setting is suggested when it reaches an R² of at least 0.3, beats the current one by at least 0.1, and was tested on
at least 20 days. Days where any setting misses by more than 3 percentage points are left out for all of them.

## How sure

Behind *Quite sure*, *Fairly sure* and *Unsure* is a confidence score from 0 to 1 (shown under *How is this worked
out?* in the header, and on hover in the How accurate table): **Quite sure** from 0.75, **Fairly sure** from 0.5, **Unsure** below. It starts from
how much of the fund is explained and is lowered by:

- weight that is estimated rather than priced, more so when the model fits poorly;
- holdings priced from an index or another listing rather than their own price;
- old holdings: a holdings list a year old counts about 60% as much as a fresh one;
- a missing exchange rate;
- a poor track record: when the typical error is half a typical day's move, the score is halved.

The last point is relative to how much the fund moves, so a volatile fund is not marked down for errors that are
small next to its daily swings.

## Data sources window

Opened from the dot in the top bar. One row per data source and what it is used for, counted since the app started.

| Column | Meaning |
|---|---|
| **Used for** | Holdings, Official prices, Symbols (matching holdings to price symbols), Prices or Exchange rates. |
| **Source** | Which service, e.g. yahoo, avanza, fi_se, openfigi. |
| **State** | **OK**, **Rate limited** (the service asked the app to slow down; it waits and retries) or **Failing**. |
| **Last answer** | When it last answered. |
| **Calls / Failed** | Requests made and how many failed. |
| **Last failure** | When and why it last failed. Hover for the whole message. |

An answer that a fund or symbol is not there also counts as an answer: a source that does not have a particular fund
is working normally.

**Open log folder** opens the folder with the app's log files, one a day, the last week kept. They record what the
app fetched and what went wrong, and are the place to look, or to send along, when something does not work. They
contain no API keys.

## Settings

Changes take effect when you click **Save and apply**; they are written to your config file and the app restarts its
updates with them. **Discard changes** goes back to what is saved, and **Show file** opens the folder with the config
file.

### Funds

Your funds, with their ISIN, currency and valuation point. **↑** and **↓** change the order (the fund list uses it
unless you choose another order under **Sort**), **Edit** changes a fund and **Remove** takes it out.

**Add a fund**: search Avanza by name or ISIN and pick the fund to fill in its details, or click **Enter manually**.
The fund editor has:

| Field | Meaning |
|---|---|
| **ISIN, Name** | The fund's identification number and the name shown in the app. |
| **Currency of the official price** | The currency the fund publishes its official price in. *your currency* means the same as yours. |
| **Valuation point** | When the fund values its holdings. *16:00 Europe/Stockholm* prices everything at 16:00 Stockholm time. *close 23:00 Europe/Stockholm* uses each market's last closing price before 23:00, which suits funds that value at the close. The fund's prospectus states which applies; the How accurate tab tests which fits the official prices. |
| **Currency-hedged** | Tick if the share class hedges currency risk; the holdings' currency moves are then left out. |
| **How much you own** | Units, or an amount in kr turned into units at the latest official price; empty for none. See [What you own](#what-you-own). |

Under **Advanced**:

| Field | Meaning |
|---|---|
| **Calendar** | The exchange whose holidays decide the fund's valuation days, e.g. XSTO for Stockholm. Normally worked out from the time zone. |
| **Exchange rate fixing** | When the fund converts foreign holdings to its own currency, if it uses a daily fixing such as 16:00 London. |
| **Holdings sources, Official price sources** | Which sources to try for this fund, in order, instead of the defaults. |
| **Index model** | Index funds or indexes for the index model, e.g. QQQ for a technology fund. Default ACWI (a world index fund). |
| **Source keys** | The fund's id at a source, when the app cannot find it by ISIN, e.g. `avanza=363` or a US fund's ticker for sec_nport. |
| **Newer weights from Avanza** | *default* follows the Data sources setting; *on* or *off* decides it for this fund alone. |

### General

| Setting | Meaning |
|---|---|
| **Language** | English or Svenska. The window switches when you save. Numbers and dates follow the language: Swedish uses a decimal comma. |
| **Show results in** | Your currency: the fund list and the big number are in it. |
| **Update every** | Seconds between updates while a market the funds invest in is open. |
| **Benchmarks** | Extra indexes or ETFs (Yahoo symbols such as ^OMX or ^GSPC) to compare with in the History tab. |
| **Alert when an estimate moves** | A desktop notification, once per fund and day, when the estimate moves at least this much. |
| **Alert when the official price differs** | A desktop notification when an official price differs at least this much from the final estimate. |
| **Data folder** | Where the database is kept. Changing it starts from an empty history. |
| **Holdings files, Official price files** | Folders for your own holdings and official price files (the *manual* sources). |

### Data sources

The default order in which sources are tried for holdings and official prices, until one has the fund:

| Holdings source | What it is |
|---|---|
| **fi_se** | Finansinspektionen's quarterly filings, for Swedish funds. |
| **sec_nport** | SEC N-PORT filings, for US funds. Needs the SEC contact in API keys. |
| **manual** | Your own file, `<ISIN>.toml`, in the holdings folder. |
| **avanza** | The top holdings and country mix from Avanza. |
| **proxy** | No holdings: the fund is estimated from its index model only. |

| Official price source | What it is |
|---|---|
| **avanza** | Funds sold in Sweden. |
| **yahoo** | Yahoo Finance. `yahoo:SYMBOL` pins a symbol. |
| **manual** | Your own file, `<ISIN>.csv`, in the official price folder. |

Swedish funds disclose their holdings quarterly, so the holdings can be up to a few months old. That is the main
reason estimates miss, and what the tuning in the How accurate tab corrects for.

**Update the largest holdings with Avanza's newer weights** (on by default): a filing (fi_se, sec_nport) is two to
three months old by the time it is published, while Avanza lists a fund's largest holdings about a month after the
fact. When Avanza's list is newer, its holdings take Avanza's weights, holdings only Avanza lists are added, and
the rest of the filing is scaled so the total stays the same. In a test on five Swedish funds this cut the tracking
error by about a fifth on average. When a fund switches between the two, its last three months are estimated again
with the weights it now uses.

### Symbol mappings

Corrections for when the automatic lookups are not good enough. Each row is a key and a value; **Add** adds a row.

- **Country indexes**: which index to move a country's holdings with while its market is closed, and for the
  estimated part. Key: a country code such as SE, or *default*. Value: one or more symbols, tried in order.
- **Other listings**: another listing to price a share with while its home market is closed. Key: the share's ISIN.
  Value: the other listing's symbol, e.g. TM for Toyota in New York.
- **Symbol overrides**: the symbol to use when the app picked the wrong one for a holding. Key: the holding's ISIN,
  CUSIP, SEDOL or FIGI. Value: a Yahoo symbol, e.g. 2330.TW.

### API keys

All optional. If an environment variable is set, it is used instead of a value saved here. Saved values are kept in
Windows Credential Manager (under *fondkoll*), not in the config file; a key written into the file by hand is moved
there the next time the app starts. Only a config file opened with `--config` keeps its keys in the file.

- **OpenFIGI API key**: faster symbol lookups for funds with many holdings.
- **SEC contact**: your name and email. The SEC requires programs to identify themselves; only needed for the
  sec_nport source.

## Words used in the app

| Word | Meaning |
|---|---|
| **Official price** | The fund's NAV (net asset value): its official price per unit, published once per valuation day. Swedish: *fondkurs*. |
| **Valuation point** | The moment the fund values its holdings for the official price. |
| **ISIN** | The 12-character international identification number of a fund or share. |
| **Your currency** | The currency results are shown in (*Show results in*). |
| **Index model** | Indexes or index funds the fund's past moves are fitted to, used for the part that cannot be priced holding by holding. |
| **ADR** | American Depositary Receipt: a US listing of a foreign share. |
| **Final estimate** | The estimate at the valuation point, compared with the official price afterwards. |
| **Typical error, tracking error** | How far the final estimates have been from the official prices lately, recent days weighing more. |
| **Replayed** | Worked out afterwards from price history, for a time the app was not running. |
| **Filled in from earlier prices** | Added to today's chart afterwards from price history. |

The estimates are not the funds' official values and are not investment advice.
