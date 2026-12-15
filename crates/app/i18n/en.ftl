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
