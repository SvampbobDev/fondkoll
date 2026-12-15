# Svenska texter i fönstret. Varje meddelande här måste också finnas i en.ftl.

## Tal, dagar och tider (locale.rs)

locale-day-mon = mån
locale-day-tue = tis
locale-day-wed = ons
locale-day-thu = tor
locale-day-fri = fre
locale-day-sat = lör
locale-day-sun = sön
locale-month-1 = jan
locale-month-2 = feb
locale-month-3 = mar
locale-month-4 = apr
locale-month-5 = maj
locale-month-6 = jun
locale-month-7 = jul
locale-month-8 = aug
locale-month-9 = sep
locale-month-10 = okt
locale-month-11 = nov
locale-month-12 = dec
locale-ago-seconds = { $n ->
    [one] för 1 sekund sedan
   *[other] för { $n } sekunder sedan
}
locale-ago-minutes = { $n ->
    [one] för 1 minut sedan
   *[other] för { $n } minuter sedan
}
locale-ago-at = kl. { $time }
locale-days = { $n ->
    [one] 1 dag
   *[other] { $n } dagar
}
# Används bara av testerna.
locale-test-args = { $n } saker

## Översta raden, tomt fönster, flikar (ui.rs)

top-updated = Uppdaterad { $when }
top-not-updated = Inte uppdaterad än
top-next-update = Nästa uppdatering kl. { $time }
top-markets-open = Öppna marknader nu: { $markets }
top-markets-closed = Inga marknader som fonderna handlar på är öppna
top-settings = Inställningar
top-settings-hover = Fonder, datakällor och nycklar
top-refresh = Uppdatera
top-refresh-hover = Uppdatera nu
top-add-fund = Lägg till fond
top-problems-hover = Problem i de senaste uppdateringarna
problems-title = Problem
empty-no-funds = Inga fonder än.
empty-add-fund = Lägg till en fond…
tab-today = Idag
tab-owns = Innehav
tab-history = Historik
tab-accuracy = Träffsäkerhet
sure-high = Säker
sure-medium = Ganska säker
sure-low = Osäker
header-stored = Senast sparade uppskattning, från { $time }. Uppdateras…

## Fondlistan (fund_list.rs)

list-sort = Sortera
list-order-yours = Din ordning
list-order-move = Dagens rörelse
list-order-name = Namn
list-updating = Uppdateras…
list-waiting = Väntar på data…

## Datakällor (sources.rs)

sources-dot-hover = { $failing ->
    [0] Datakällor: när var och en senast svarade och senast misslyckades
   *[other] Datakällor: när var och en senast svarade och senast misslyckades ({ $failing } misslyckas)
}
sources-title = Datakällor
sources-open-logs = Öppna loggmappen
sources-open-logs-hover = Allt programmet har gjort, en fil per dag: { $path }
sources-none = Ingen källa har tillfrågats än.
sources-note = Räknat sedan programmet startade. Ett svar om att en fond eller symbol inte finns räknas också som svar.
sources-col-role = Används för
sources-col-source = Källa
sources-col-state = Läge
sources-col-last-answer = Senaste svar
sources-col-calls = Anrop
sources-col-failed = Misslyckade
sources-col-last-failure = Senaste fel
sources-ok = OK
sources-rate-limited = Begränsad
sources-failing = Misslyckas
sources-never = Aldrig
role-holdings = Innehav
role-navs = Fondkurser
role-symbols = Symboler
role-prices = Kurser
role-fx = Växelkurser

## Uppdateringar (update.rs)

update-available = Version { $version } finns
update-install = Installera
update-install-hover = Ladda ner, kontrollera och installera den
update-download = Ladda ner
update-download-hover = Den här versionen kan inte installeras härifrån; öppna dess sida
update-whats-new = Nyheter
update-downloading = Laddar ner { $version }
update-installed = Version { $version } installerad
update-restart = Starta om
update-restart-hover = Starta den nya versionen nu
update-failed = Uppdateringen misslyckades
update-checks-off = Sökning efter uppdateringar är av ([update] check i fondkoll.toml)
update-checking = Söker efter uppdateringar…
update-up-to-date = Senaste versionen (kollat kl. { $time }). Klicka för att kolla igen.
update-check-failed = Sökningen efter uppdateringar misslyckades: { $error }
update-click-to-retry = Klicka för att försöka igen.
update-click-to-check = Klicka för att söka efter uppdateringar
update-no-notes = Inga versionsanteckningar
