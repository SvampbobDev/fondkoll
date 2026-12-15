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

## Fondens rubrik (header.rs)

how-title = Hur räknas det ut?
header-hedged = Valutasäkrad
header-no-estimate = Ingen uppskattning än
header-since = { $day ->
    [today] dagens fondkurs
    [yesterday] gårdagens fondkurs
    [mon] måndagens fondkurs
    [tue] tisdagens fondkurs
    [wed] onsdagens fondkurs
    [thu] torsdagens fondkurs
    [fri] fredagens fondkurs
    [sat] lördagens fondkurs
    [sun] söndagens fondkurs
   *[date] fondkursen den { $date }
}
header-up = Upp sedan { $since }.
header-down = Ned sedan { $since }.
header-unchanged = Oförändrad sedan { $since }.
header-error = De flesta dagar hamnar fondkursen högst { $error } ifrån det här.
header-valuation-today = Dagens fondkurs sätts kl. { $time } och kommer oftast ut på kvällen.
header-valuation-later = Nästa fondkurs sätts { $day } kl. { $time } och kommer oftast ut samma kväll.
header-fx = I { $currency }: { $change }; växelkursen bidrar med { $fx }.
header-last-price = Senaste fondkurs: { $price } { $currency } den { $date } ({ $change }).
header-last-price-no-change = Senaste fondkurs: { $price } { $currency } den { $date }.
header-measured-from = Mätt från { $time }, när senaste fondkursen sattes.
header-estimate-for = En uppskattning av fondkursen (NAV) som sätts { $time }.
header-updated-at = Uppdaterad kl. { $time }.
header-coverage = Prissatt live: { $share } av fonden (täckning).
header-score = Säkerhetspoäng { $score }, från 0 till 1.
header-typical-error = Typiskt fel ±{ $error }: det senaste felet för slutliga uppskattningar mot fondkurserna, skalat efter hur fullständiga dagens data är.
header-tracking-error = Avvikelse ±{ $error }: det senaste kvadratiska medelfelet för slutliga uppskattningar mot fondkurserna.
header-holdings = Innehav: { $kind } ({ $source }) per { $date } · { $positions ->
    [one] 1 innehav
   *[other] { $positions } innehav
} · { $disclosed } redovisat · { $mapped } kopplat till börssymboler
header-holdings-pending = { " · " }{ $n } kvar att slå upp
header-kind-regulatory = myndighetsrapport
header-kind-issuer = fondbolagets fil
header-kind-aggregator = mäklardata
header-kind-manual = din egen fil
header-kind-proxy = indexmodell
header-exact-price = Senaste fondkurs exakt: { $price } { $currency } den { $date }, från { $source }.
header-exact-price-no-source = Senaste fondkurs exakt: { $price } { $currency } den { $date }.
header-model = Indexmodell: { $terms } · R² { $r2 } över { $days ->
    [one] 1 dag
   *[other] { $days } dagar
} · { $used }
header-model-used = används för den uppskattade delen
header-model-weak = för svag passning för att användas
header-isin = ISIN { $isin }

## Idag-fliken (ui.rs)

today-estimate = Uppskattning ({ $currency })
today-filled-in = Ifyllt från tidigare kurser
today-moved-most = Det som påverkade mest
today-col-holding = Innehav
today-col-share = Andel av fonden
today-col-price = Kurs idag
today-col-currency = Valuta
today-col-effect = Effekt på fonden
today-currency-effect = Valutaeffekt
today-local-return = Rörelse i lokala kurser
today-fx-contribution = Vad växelkurserna bidrog med
today-fund-currency = { $fund } mot { $base }
today-no-rate = Ingen växelkurs för
today-estimated-part = Uppskattad del
today-share-of-fund = Andel av fonden
today-estimated-move = Uppskattad rörelse
today-effect = Effekt på fonden
today-method = Metod
today-method-quality = { $method } (kvalitet { $quality })
today-price-source = Var kursen kommer ifrån
today-region = Region
today-currency = Valuta
today-unknown = Okänd
status-live = Live
status-alt-listing = Annan notering
status-proxy = Från ett index
status-cash = Kassa
status-closed = Börsen stängd
status-stale = Gammal kurs
status-untracked = Följs inte
region-sweden = Sverige
region-nordics = Norden utom Sverige
region-europe = Europa
region-north-america = Nordamerika
region-japan = Japan
region-asia-pacific = Asien och Stillahavet
region-emerging = Tillväxtmarknader
region-unknown = Okänd

## Träffsäkerhet-fliken (accuracy.rs)

accuracy-sentence = { $days ->
    [one] Under den senaste dagen hamnade uppskattningen högst { $error } ifrån fondkursen.
   *[other] Under de senaste { $days } dagarna hamnade uppskattningen en vanlig dag högst { $error } ifrån fondkursen, och visade rätt riktning { $hit } av gångerna.
}
accuracy-sentence-no-direction = { $days ->
    [one] Under den senaste dagen hamnade uppskattningen högst { $error } ifrån fondkursen.
   *[other] Under de senaste { $days } dagarna hamnade uppskattningen en vanlig dag högst { $error } ifrån fondkursen.
}
accuracy-none-yet = Inga fondkurser att jämföra med än: varje dags sista uppskattning sparas vid värderingstidpunkten.
accuracy-suggestion = En annan värderingstidpunkt, { $candidate }, stämmer bättre med fondens kurser.
accuracy-use-it = Använd den
accuracy-use-it-hover = Sparar den i fondens inställningar. Fondens uppskattningar hittills raderas och tidigare dagar räknas om med den nya inställningen.
accuracy-saved = Sparat. Tidigare dagar räknas om med { $candidate }.
accuracy-save-failed = Kunde inte spara: { $error }
accuracy-official-price = Fondkurs
accuracy-estimate = Uppskattning
accuracy-difference = Skillnad
accuracy-typical-error = Typiskt fel
accuracy-col-day = Dag
accuracy-col-estimate = Uppskattning
accuracy-col-official = Fondkurs
accuracy-col-difference = Skillnad
accuracy-col-sure = Hur säker
accuracy-folded-hover = Fonden publicerade ingen fondkurs { $days }; den här täcker även den dagen, och uppskattningen gäller dagarna tillsammans.
accuracy-none-published = ingen publicerad
accuracy-none-published-hover = Fonden publicerade ingen fondkurs den här dagen; uppskattningen räknas in i nästa dags.
accuracy-waiting = väntar
accuracy-score-hover = Säkerhetspoäng { $score }, från 0 till 1
accuracy-includes = inkl. { $days }
accuracy-replayed = omräknad
accuracy-stats = { $days ->
    [one] 1 dag med fondkurs
   *[other] { $days } dagar med fondkurs
} · medelabsolutfel { $mae } · RMSE { $rmse } · snedvridning { $bias } · rätt riktning { $direction } · korrelation { $correlation }
accuracy-stats-none = { $days ->
    [one] 1 slutlig uppskattning, ingen med fondkurs än
   *[other] { $days } slutliga uppskattningar, ingen med fondkurs än
}
accuracy-outliers = { $n ->
    [one] 1 avvikande dag utelämnad
   *[other] { $n } avvikande dagar utelämnade
}
accuracy-replayed-days = { $n } av { $days } dagar omräknade från 15-minuters- eller timkurser med dagens innehav.
accuracy-tracking = Avvikelse ±{ $error }.
accuracy-tracking-relative = Avvikelse ±{ $error }: { $relative } av en vanlig dags rörelse (±{ $volatility }); den påverkar hur säker uppskattningen är.
accuracy-scale = Hela uppskattningen är justerad ×{ $factor }.
accuracy-residual-beta = Den uppskattade delen är justerad ×{ $factor }.
accuracy-valuation-title = Värderingstidpunkter testade { $date }
accuracy-valuation-better = Den föreslagna har R² { $best } mot { $current } för den nuvarande, över { $days } dagar.
accuracy-valuation-too-few = { $days } dagar att testa värderingstidpunkter på hittills; { $needed } behövs.
accuracy-valuation-none-better = Ingen testad värderingstidpunkt passar tydligt bättre än den nuvarande (R² { $r2 } över { $days } dagar).
accuracy-valuation-explained = Varje inställning räknar om fondens tidigare dagar från 15-minuterskurser, utan justering. R² visar hur mycket av fondkursens rörelser uppskattningarna följer (1 är allt); RMSE är deras typiska miss.
accuracy-col-valuation = Värderingstidpunkt
accuracy-col-fx = Växelkurs
accuracy-fx-at-valuation = vid värderingstidpunkten
accuracy-current = nuvarande
accuracy-suggested = föreslagen

## Innehav-fliken (holdings.rs)

owns-no-estimate = Ingen uppskattning än: innehaven visas med den första.
owns-summary = { $shown } av { $total } innehav, { $share } av fonden. Kurser och valutor är rörelser sedan senaste fondkursen; effekten är före justering.
owns-filter-hint = Filtrera på namn, symbol eller ISIN
owns-show-all = Alla innehav
owns-show-attention = Gammal kurs eller följs inte
owns-clear = Rensa
owns-col-name = Namn
owns-col-symbol = Symbol
owns-col-trades-in = Handlas i
owns-sort = Sortera
owns-country = Land: { $country }
owns-explain-live = Prissatt från sin egen notering
owns-explain-alt-listing = Prissatt från en annan notering (ADR eller annan börs), omräknad med växelkursen
owns-explain-proxy = Dess börs är stängd: följer ett index för landet
owns-explain-cash = Kassa: bara växelkurser påverkar den
owns-explain-closed = Dess börs har inte öppnat sedan senaste fondkursen: kursen oförändrad
owns-explain-stale = Dess börs har handlat, men det finns ingen nyare kurs: antas oförändrad
owns-explain-untracked = Ingen notering hittad: uppskattas med resten av fonden

## Historik-fliken (history.rs)

history-unavailable = Historiken finns inte än: { $error }
history-no-prices = Inga fondkurser sparade för den här fonden än.
history-no-bench-prices = Inga dagliga kurser sparade än för { $symbols }. De hämtas i bakgrunden.
history-export = Exportera CSV…
history-export-hover = Fondkurser, uppskattningar under dagen och slutliga uppskattningar för alla fonder, som tre CSV-filer
history-exported = { $navs } fondkurser, { $intraday } uppskattningar under dagen och { $finals } slutliga uppskattningar sparade i { $path }
history-open-folder = Öppna mappen
history-export-failed = Exporten misslyckades: { $error }
history-fund-currency = Fondens valuta
history-fund-currency-hover = Varje fond i den valuta dess fondkurs publiceras i
history-base-currency-hover = Alla fonder omräknade med varje dags växelkurs, så att fonder i olika valutor kan jämföras rättvist
history-compare = Jämför
history-benchmark = Jämförelseindex
history-benchmark-hover = Fondens indexmodell och jämförelseindexen i Inställningar → Allmänt, från dagliga stängningskurser
history-change-in = Förändring sedan { $date } i { $currency }. Från fondkurserna; utdelningar läggs inte tillbaka.
history-change-own = Förändring sedan { $date } i varje fonds egen valuta. Från fondkurserna; utdelningar läggs inte tillbaka.
history-change-own-bench = Förändring sedan { $date } i varje fonds och varje jämförelseindex egen valuta. Från fondkurserna; utdelningar läggs inte tillbaka.
history-no-fx = Ingen växelkurshistorik sparad än för { $names }: visas i sin egen valuta. Den hämtas i bakgrunden.
history-period-day = 1 d
history-period-week = 1 v
history-period-months = { $n } m
history-period-ytd = i år
history-period-years = { $n } år
history-period-years-pa = { $n } år/år
history-period-max = Max
history-volatility = Volatilitet { $range }
history-volatility-hover = Hur mycket de dagliga rörelserna varierar över diagrammets period, per år (standardavvikelse)
history-drawdown = Största fall { $range }
history-drawdown-hover = Största fallet från en topp inom diagrammets period
history-return-hover = { $total } från { $from } till { $to }
history-return-hover-annual = { $total } från { $from } till { $to } · { $annual } per år
history-too-short = Den sparade historiken räcker inte så långt bakåt
history-past-days = Tidigare dagar
history-no-past-days = Inga tidigare värderingsdagar sparade än.
history-window = { $start } till { $end }
history-estimate-at-valuation = Uppskattning vid värderingstidpunkten
history-official-price = fondkurs
history-difference = skillnad { $difference }
history-none-published = ingen fondkurs publicerad; räknas in i nästa dag
history-not-yet = fondkursen inte publicerad än
history-replayed = · omräknad från kurshistorik
history-no-intraday = Inga uppskattningar under dagen sparade för den här dagen.
history-final-estimate = Slutlig uppskattning
