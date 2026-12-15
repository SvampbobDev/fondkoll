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
