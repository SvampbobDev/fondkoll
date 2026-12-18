# English texts of the window. Every message here must also be in sv.ftl.

## Numbers, days and times (locale.rs)

locale-day-mon = Mon
locale-day-tue = Tue
locale-day-wed = Wed
locale-day-thu = Thu
locale-day-fri = Fri
locale-day-sat = Sat
locale-day-sun = Sun
locale-month-1 = Jan
locale-month-2 = Feb
locale-month-3 = Mar
locale-month-4 = Apr
locale-month-5 = May
locale-month-6 = Jun
locale-month-7 = Jul
locale-month-8 = Aug
locale-month-9 = Sep
locale-month-10 = Oct
locale-month-11 = Nov
locale-month-12 = Dec
locale-ago-seconds = { $n ->
    [one] 1 second ago
   *[other] { $n } seconds ago
}
locale-ago-minutes = { $n ->
    [one] 1 minute ago
   *[other] { $n } minutes ago
}
locale-ago-at = at { $time }
locale-days = { $n ->
    [one] 1 day
   *[other] { $n } days
}
# Used only by the tests.
locale-test-args = { $n } items

## Top bar, empty window, tabs (ui.rs)

top-updated = Updated { $when }
top-not-updated = Not updated yet
top-next-update = Next update at { $time }
top-markets-open = Markets open now: { $markets }
top-markets-closed = No markets the funds trade on are open
top-settings = Settings
top-settings-hover = Funds, data sources and keys
top-refresh = Refresh
top-refresh-hover = Update now
top-add-fund = Add fund
top-problems-hover = Problems in the last updates
problems-title = Problems
quick-add-question = Which fund do you own?
quick-add-hint = e.g. Robur Technology
quick-add-help = We work out where its holdings and price come from. You can change that later in Settings.
quick-add-manual = Not on Avanza? Add it by ISIN in Settings.
quick-add-already = { $name } is already in your list.
quick-add-save-failed = Could not save the fund: { $error }
quick-add-waiting = Getting your fund ready…
quick-add-window = Add a fund
owned-units = You own { $units } units
owned-today = { $gain } today
owned-add = Add how much you own
owned-change = Change
owned-kind-units = units
owned-save = Save
owned-cancel = Cancel
owned-invalid = Enter a positive number, or leave it empty to remove the amount.
owned-no-price = Enter units until the fund's first official price is in.
owned-save-failed = Could not save the amount: { $error }
portfolio-title = Your funds today
portfolio-covered = { $covered } of { $owned } funds
settings-fund-units = How much you own
tab-today = Today
tab-owns = What it owns
tab-history = History
tab-accuracy = How accurate
sure-high = Quite sure
sure-medium = Fairly sure
sure-low = Unsure
header-stored = Last saved estimate, from { $time }. Updating…

## Fund list (fund_list.rs)

list-sort = Sort
list-order-yours = Your order
list-order-move = Today's move
list-order-name = Name
list-updating = Updating…
list-waiting = Waiting for data…

## Data sources (sources.rs)

sources-dot-hover = { $failing ->
    [0] Data sources: when each last answered and last failed
   *[other] Data sources: when each last answered and last failed ({ $failing } failing)
}
sources-title = Data sources
sources-open-logs = Open log folder
sources-open-logs-hover = Everything the app did, one file a day: { $path }
sources-none = No source has been asked yet.
sources-note = Counted since the program started. An answer that a fund or symbol is not there also counts as an answer.
sources-col-role = Used for
sources-col-source = Source
sources-col-state = State
sources-col-last-answer = Last answer
sources-col-calls = Calls
sources-col-failed = Failed
sources-col-last-failure = Last failure
sources-ok = OK
sources-rate-limited = Rate limited
sources-failing = Failing
sources-never = Never
role-holdings = Holdings
role-navs = Official prices
role-symbols = Symbols
role-prices = Prices
role-fx = Exchange rates

## Updates (update.rs)

update-available = Version { $version } available
update-install = Update
update-install-hover = Download, check and install it
update-download = Download
update-download-hover = This version cannot be installed from here; open its page
update-whats-new = What's new
update-downloading = Downloading { $version }
update-installed = Version { $version } installed
update-restart = Restart
update-restart-hover = Start the new version now
update-failed = Update failed
update-checks-off = Update checks are off ([update] check in fondkoll.toml)
update-checking = Checking for updates…
update-up-to-date = Up to date (checked at { $time }). Click to check again.
update-check-failed = Update check failed: { $error }
update-click-to-retry = Click to try again.
update-click-to-check = Click to check for updates
update-no-notes = No release notes

## Fund header (header.rs)

how-title = How is this worked out?
today-breakdown-title = What today's move is made of
header-hedged = Currency-hedged
header-no-estimate = No estimate yet
header-since = { $day ->
    [today] today's official price
    [yesterday] yesterday's official price
    [mon] Monday's official price
    [tue] Tuesday's official price
    [wed] Wednesday's official price
    [thu] Thursday's official price
    [fri] Friday's official price
    [sat] Saturday's official price
    [sun] Sunday's official price
   *[date] the official price of { $date }
}
header-up = Up since { $since }.
header-down = Down since { $since }.
header-unchanged = Unchanged since { $since }.
header-error = On most days the official price ends up within { $error } of this.
header-valuation-today = Today's official price is set at { $time } and usually comes out in the evening.
header-valuation-later = The next official price is set on { $day } at { $time } and usually comes out that evening.
header-fx = In { $currency }: { $change }; the exchange rate adds { $fx }.
header-last-price = Last official price: { $price } { $currency } on { $date } ({ $change }).
header-last-price-no-change = Last official price: { $price } { $currency } on { $date }.
header-measured-from = Measured from { $time }, when the last official price was set.
header-estimate-for = An estimate of the official price (NAV) set { $time }.
header-updated-at = Updated at { $time }.
header-coverage = Priced live: { $share } of the fund (coverage).
header-score = Confidence score { $score }, from 0 to 1.
header-typical-error = Typical error ±{ $error }: the recent error of final estimates against the official prices, scaled by how complete today's data is.
header-tracking-error = Tracking error ±{ $error }: the recent root-mean-square error of final estimates against the official prices.
header-holdings = Holdings: { $kind } ({ $source }) as of { $date } · { $positions ->
    [one] 1 position
   *[other] { $positions } positions
} · { $disclosed } disclosed · { $mapped } matched to market symbols
header-holdings-reweighted = { " · " }largest holdings re-weighted from { $source } as of { $date }
header-holdings-pending = { " · " }{ $n } still to look up
header-kind-regulatory = regulatory filing
header-kind-issuer = fund company file
header-kind-aggregator = broker data
header-kind-manual = your own file
header-kind-proxy = index model
header-exact-price = Last official price exactly: { $price } { $currency } on { $date }, from { $source }.
header-exact-price-no-source = Last official price exactly: { $price } { $currency } on { $date }.
header-model = Index model: { $terms } · R² { $r2 } over { $days ->
    [one] 1 day
   *[other] { $days } days
} · { $used }
header-model-used = used for the estimated part
header-model-weak = fit too weak to use
header-isin = ISIN { $isin }

## Charts (chart.rs)

chart-reset = Reset
chart-zoom-hint = Ctrl + scroll to zoom

## Today tab (ui.rs)

today-estimate = Estimate ({ $currency })
today-filled-in = Filled in from earlier prices
today-price-set = official price set { $time }
today-moved-most = What moved it most
today-col-holding = Holding
today-col-share = Share of fund
today-col-price = Price today
today-col-currency = Currency
today-col-effect = Effect on the fund
today-currency-effect = Currency effect
today-local-return = Move in local prices
today-fx-contribution = What exchange rates added
today-fund-currency = { $fund } against { $base }
today-no-rate = No exchange rate for
today-estimated-part = Estimated part
today-share-of-fund = Share of the fund
today-estimated-move = Estimated move
today-effect = Effect on the fund
today-method = Method
today-method-quality = { $method } (quality { $quality })
today-price-source = Where the price comes from
today-region = Region
today-currency = Currency
today-unknown = Unknown
status-live = Live
status-alt-listing = Other listing
status-proxy = From an index
status-cash = Cash
status-closed = Market closed
status-stale = Old price
status-untracked = Not tracked
region-sweden = Sweden
region-nordics = Nordics ex Sweden
region-europe = Europe
region-north-america = North America
region-japan = Japan
region-asia-pacific = Asia-Pacific
region-emerging = Emerging markets
region-unknown = Unknown

## How accurate tab (accuracy.rs)

accuracy-sentence = { $days ->
    [one] On the last day the estimate was within { $error } of the official price.
   *[other] Over the last { $days } days the estimate was within { $error } of the official price on a typical day, and got the direction right { $hit } of the time.
}
accuracy-sentence-no-direction = { $days ->
    [one] On the last day the estimate was within { $error } of the official price.
   *[other] Over the last { $days } days the estimate was within { $error } of the official price on a typical day.
}
accuracy-none-yet = No official prices to compare with yet: each day's last estimate is saved at the valuation point.
accuracy-suggestion = Another valuation point, { $candidate }, matches this fund's official prices better.
accuracy-use-it = Use it
accuracy-use-it-hover = Saves it in the fund's settings. The fund's estimates so far are deleted and its past days worked out again with the new setting.
accuracy-saved = Saved. Past days are being worked out again with { $candidate }.
accuracy-save-failed = Could not save it: { $error }
accuracy-official-price = Official price
accuracy-estimate = Estimate
accuracy-difference = Difference
accuracy-typical-error = Typical error
accuracy-col-day = Day
accuracy-col-estimate = Estimate
accuracy-col-official = Official price
accuracy-col-difference = Difference
accuracy-col-sure = How sure
accuracy-folded-hover = The fund published no official price on { $days }; this one covers it, and the estimate is the days together.
accuracy-none-published = none published
accuracy-none-published-hover = The fund published no official price this day; the estimate counts in the next day's.
accuracy-waiting = waiting
accuracy-score-hover = Confidence score { $score }, from 0 to 1
accuracy-includes = incl. { $days }
accuracy-replayed = replayed
accuracy-stats = { $days ->
    [one] 1 day with an official price
   *[other] { $days } days with an official price
} · mean abs. error { $mae } · RMSE { $rmse } · bias { $bias } · direction right { $direction } · correlation { $correlation }
accuracy-stats-none = { $days ->
    [one] 1 final estimate, none with an official price yet
   *[other] { $days } final estimates, none with an official price yet
}
accuracy-outliers = { $n ->
    [one] 1 outlier day left out
   *[other] { $n } outlier days left out
}
accuracy-replayed-days = { $n } of { $days } days replayed from 15-minute or hourly prices with today's holdings.
accuracy-tracking = Tracking error ±{ $error }.
accuracy-tracking-relative = Tracking error ±{ $error }: { $relative } of a typical day's move (±{ $volatility }); it feeds into how sure the estimate is.
accuracy-scale = The whole estimate is tuned ×{ $factor }.
accuracy-residual-beta = The estimated part is tuned ×{ $factor }.
accuracy-valuation-title = Valuation points tested on { $date }
accuracy-valuation-better = The suggested one has R² { $best } against { $current } for the current one, over { $days } days.
accuracy-valuation-too-few = { $days } days to test valuation points on so far; { $needed } are needed.
accuracy-valuation-none-better = No tested valuation point fits clearly better than the current one (R² { $r2 } over { $days } days).
accuracy-valuation-explained = Each setting replays the fund's past days from 15-minute prices, without tuning. R² says how much of the official price's moves its estimates follow (1 is all); RMSE is their typical miss.
accuracy-col-valuation = Valuation point
accuracy-col-fx = Exchange rate
accuracy-fx-at-valuation = at the valuation point
accuracy-current = current
accuracy-suggested = suggested

## What it owns tab (holdings.rs)

owns-no-estimate = No estimate yet: the holdings appear with the first one.
owns-summary = { $shown } of { $total } holdings, { $share } of the fund. Prices and currencies are moves since the last official price; the effect is before tuning.
owns-filter-hint = Filter by name, symbol or ISIN
owns-show-all = All holdings
owns-show-attention = Old price or not tracked
owns-clear = Clear
owns-col-name = Name
owns-col-symbol = Symbol
owns-col-trades-in = Trades in
owns-sort = Sort
owns-country = Country: { $country }
owns-explain-live = Priced from its own listing
owns-explain-alt-listing = Priced from another listing (ADR or secondary exchange), converted at the exchange rate
owns-explain-proxy = Its market is closed: moved with an index for its country
owns-explain-cash = Cash: only exchange rates move it
owns-explain-closed = Its market has not opened since the last official price: price unchanged
owns-explain-stale = Its market has traded, but there is no newer price: assumed unchanged
owns-explain-untracked = No listing found: estimated with the rest of the fund

## History tab (history.rs)

history-unavailable = History is not available yet: { $error }
history-no-prices = No official prices stored for this fund yet.
history-no-bench-prices = No daily prices stored yet for { $symbols }. They are fetched in the background.
history-export = Export CSV…
history-export-hover = Official prices, intraday estimates and final estimates of all funds, as three CSV files
history-exported = { $navs } official prices, { $intraday } intraday estimates and { $finals } final estimates written to { $path }
history-open-folder = Open folder
history-export-failed = Export failed: { $error }
history-fund-currency = Fund's currency
history-fund-currency-hover = Each fund in the currency its official price is published in
history-base-currency-hover = Every fund converted at each day's exchange rate, so funds in different currencies compare fairly
history-compare = Compare
history-benchmark = Benchmark
history-benchmark-hover = The fund's index model and the benchmarks set in Settings → General, from daily closing prices
history-change-in = Change since { $date } in { $currency }. From the official prices; dividends paid out are not added back.
history-change-own = Change since { $date } in each fund's own currency. From the official prices; dividends paid out are not added back.
history-change-own-bench = Change since { $date } in each fund's and each benchmark's own currency. From the official prices; dividends paid out are not added back.
history-no-fx = No exchange-rate history stored yet for { $names }: shown in its own currency. It is fetched in the background.
history-period-day = 1D
history-period-week = 1W
history-period-months = { $n }M
history-period-ytd = YTD
history-period-years = { $n }Y
history-period-years-pa = { $n }Y p.a.
history-period-max = Max
history-volatility = Volatility { $range }
history-volatility-hover = How much the daily moves vary over the chart's range, per year (standard deviation)
history-drawdown = Largest fall { $range }
history-drawdown-hover = Largest fall from a peak within the chart's range
history-return-hover = { $total } from { $from } to { $to }
history-return-hover-annual = { $total } from { $from } to { $to } · { $annual } per year
history-too-short = The stored history does not reach back this far
history-past-days = Past days
history-no-past-days = No past valuation days recorded yet.
history-window = { $start } to { $end }
history-estimate-at-valuation = Estimate at the valuation point
history-official-price = official price
history-difference = difference { $difference }
history-none-published = no official price published; counted in the next day
history-not-yet = official price not published yet
history-replayed = · replayed from price history
history-no-intraday = No intraday estimates stored for this day.
history-final-estimate = Final estimate

## Settings (settings.rs)

settings-title = Settings
settings-cannot-edit = Cannot edit the config file: { $error }
settings-fix-file = Fix the file in an editor, then open Settings again.
settings-tab-funds = Funds
settings-tab-general = General
settings-tab-sources = Data sources
settings-tab-mappings = Symbol mappings
settings-tab-keys = API keys
settings-save = Save and apply
settings-save-disabled = Finish or cancel the fund you are editing first
settings-discard = Discard changes
settings-show-file = Show file
settings-show-file-hover = Opens the folder with the config file, for settings not in this window
settings-saved = Saved to { $path } and applied.
settings-already-listed = { $name } is already in the list.
settings-click-save = Click Save and apply to use the change.
settings-your-funds = Your funds
settings-no-funds = No funds yet. Add one below.
settings-col-fund = Fund
settings-col-currency = Currency
settings-default-valuation = 16:00 Europe/Stockholm (default)
settings-move-up = Move up
settings-move-down = Move down
settings-edit = Edit
settings-remove = Remove
settings-removed = Removed { $name }. Click Save and apply to confirm.
settings-fund-gone = { $isin } is no longer in { $path }.
settings-add-fund = Add a fund
settings-add-fund-help = Search Avanza by name or ISIN, or enter the details yourself.
settings-search-hint = e.g. Robur Technology or SE0000538944
settings-search = Search
settings-enter-manually = Enter manually
settings-pick-hover = Fill in the details from Avanza's fund guide
settings-edit-fund = Edit fund
settings-new-fund = New fund
settings-name = Name
settings-fund-currency = Currency of the official price
settings-valuation = Valuation point
settings-valuation-help = "HH:MM Zone" prices all holdings at that moment; "close HH:MM Zone" uses each market's last close before that time.
settings-hedged = Currency-hedged
settings-hedged-check = the share class hedges currency risk
settings-advanced = Advanced
settings-calendar = Calendar
settings-calendar-hint = from the time zone, e.g. XSTO
settings-fx-fixing = Exchange rate fixing
settings-fx-fixing-hint = at the valuation point, e.g. 16:00 Europe/London
settings-fx-fixing-hover = When the fund converts foreign holdings to its own currency, if it uses a daily fixing such as the WM/Reuters 16:00 London rate
settings-holdings-sources = Holdings sources
settings-nav-sources = Official price sources
settings-proxies = Index model
settings-proxies-hint = default ACWI, e.g. QQQ
settings-source-keys = Source keys
settings-source-keys-hint = e.g. sec_nport=AGTHX, avanza=363
settings-done = Done
settings-cancel = Cancel
settings-default = default
settings-order-hint = comma-separated, in order
settings-your-currency = your currency
settings-language = Language
settings-show-results-in = Show results in
settings-update-every = Update every
settings-update-every-hover = While a market the funds invest in is open
settings-benchmarks = Benchmarks
settings-benchmarks-hover = Yahoo symbols to compare funds with in the History tab, besides each fund's index model
settings-alert-move = Alert when an estimate moves
settings-alert-move-hover = A desktop notification once per fund and day when the estimate moves at least this much
settings-alert-nav = Alert when the official price differs
settings-alert-nav-hover = A desktop notification when an official price differs at least this much from the final estimate
settings-off = off
settings-on = on
settings-fresher-weights = Update the largest holdings with Avanza's newer weights
settings-fresher-weights-help = Filings are 2–3 months old; Avanza lists the largest holdings about a month after the fact. Used when Avanza's list is newer.
settings-fund-fresher-weights = Newer weights from Avanza
settings-data-folder = Data folder
settings-holdings-files = Holdings files
settings-nav-files = Official price files
settings-folders-help = Empty folders use the defaults shown. The data folder holds the database; changing it starts from an empty history.
settings-source-order = Default order of data sources
settings-source-order-help = Tried in order until one has the fund. A fund can set its own order under Advanced.
settings-sources-holdings = Holdings
settings-sources-navs = Official prices
settings-src-fi-se = Swedish funds: Finansinspektionen's quarterly filings
settings-src-sec-nport = US funds: SEC N-PORT filings (needs the SEC contact)
settings-src-manual-holdings = your own <ISIN>.toml file in the holdings folder
settings-src-avanza-holdings = top holdings and country mix from Avanza
settings-src-proxy = no holdings: the official price's moves fitted to indexes
settings-src-avanza-navs = funds sold in Sweden
settings-src-yahoo = Yahoo Finance; "yahoo:SYMBOL" pins a symbol
settings-src-manual-navs = your own <ISIN>.csv file in the official price folder
settings-keys-note-store = All optional. An environment variable wins over a value saved here. Saved values are kept in Windows Credential Manager, not in the config file.
settings-keys-note-file = All optional. An environment variable wins over a value saved here. This config file is not the one in %APPDATA%\fondkoll, so saved values are written into it.
settings-show-values = Show values
settings-key-openfigi = OpenFIGI API key
settings-key-openfigi-help = Higher rate limits when looking up holdings' symbols.
settings-key-sec = SEC contact
settings-key-sec-help = Your name and email, e.g. "Jane Doe jane@example.com". The SEC asks programs to identify themselves; only needed for the sec_nport holdings source.
settings-value = Value
settings-env-var = Environment variable
settings-in-use-env = In use: from the environment variable { $name }.
settings-in-use-value = In use: the value above.
settings-not-set = Not set.
settings-add = Add
settings-mappings-note = Saving restarts the updates with the new tables; these mappings take precedence over stored lookups.
settings-map-proxies = Country indexes
settings-map-proxies-key = country code (SE) or default
settings-map-proxies-value = symbols, tried in order: ^OMX, EWD
settings-map-proxies-help = Move holdings whose market is closed, and the part of a fund that is not priced holding by holding. A country set here replaces the bundled indexes for it (config/proxies.toml).
settings-map-alt = Other listings
settings-map-alt-key = share ISIN
settings-map-alt-value = ADR or other listing, e.g. TM
settings-map-alt-help = Priced while the home market is closed, converted to the share's currency. Added to the bundled table (config/alt_listings.toml); an ISIN set here replaces its entry.
settings-map-tickers = Symbol overrides
settings-map-tickers-key = ISIN, CUSIP, SEDOL or FIGI
settings-map-tickers-value = Yahoo symbol, e.g. 2330.TW
settings-map-tickers-help = The symbol to price a holding with when the automatic lookup picks the wrong one, for all funds. A fund can have its own overrides in the file ([fund.ticker_overrides]).
settings-err-source-key = source keys: "{ $pair }" should be source=key
settings-err-base-currency = Show results in: { $error }
settings-err-no-key = { $value } has no key
settings-err-no-symbol = { $key } has no symbol
settings-err-one-symbol = { $key } can have only one symbol
settings-err-twice = { $key } is listed twice

## Fund search (lookup.rs)

lookup-no-match = No funds on Avanza match "{ $query }".
lookup-search-failed = Search failed: { $error }
lookup-no-isin = Avanza gives no ISIN for { $name }.
lookup-guide-failed = Could not read the fund guide: { $error }
lookup-us-fund = US funds are valued at the New York close.
lookup-americas = { $share } in the Americas: suggested pricing at each market's close (after the US close). If the index model fits poorly (R² near 0) after adding, try "{ $other }".
lookup-not-americas = Mostly outside the Americas: suggested a 16:00 snapshot. If the index model fits poorly (R² near 0) after adding, try "{ $other }".

## Desktop alerts (ui.rs)

alert-move-title = { $fund } { $change }
alert-move-body = Estimated move since the last official price, { $coverage } priced live.
alert-nav-title = { $fund }: official price { $change }
alert-nav-body = The official price for { $date } moved { $change }; the estimate was { $estimated }.
