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
empty-no-funds = No funds yet.
empty-add-fund = Add a fund…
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

## Today tab (ui.rs)

today-estimate = Estimate ({ $currency })
today-filled-in = Filled in from earlier prices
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
