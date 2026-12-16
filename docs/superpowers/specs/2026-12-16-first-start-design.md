# First start — design

Stage 3 of the UI redesign (`2026-12-15-ui-redesign-design.md`, "First start"). Approved 2026-12-16.

## Intent

Someone who just installed Fondkoll and has no funds should get their first fund tracked by typing its name and
clicking it, without opening Settings or seeing technical fields. The same quick search serves anyone adding a fund
later.

## Goals

* With no funds: the fund list is hidden and the middle of the window shows a large search box, *Which fund do you
  own?*, with the hint *e.g. Robur Technology*.
* Search runs half a second after typing stops, or on Enter, through Avanza as Settings does (`lookup.rs`).
* Results show the fund's name only. (The spec said name and type; Avanza's search answer carries only the name, and
  the type would cost one request per result. Names already carry share class and currency.)
* Clicking a result shows a spinner on that row, fetches the fund guide, and adds the fund with the suggested
  settings (name, currency, ISIN, suggested valuation point; holdings and NAV sources stay the defaults), saves the
  config and reloads the engine. The new fund is selected; its first estimate comes with the next update.
* A fund already in the list is selected instead, with a short note.
* Errors (no match, no ISIN, Avanza failing) appear as a plain line under the box.
* Under the box: *We work out where its holdings and price come from. You can change that later in Settings.* and a
  link *Not on Avanza? Add it by ISIN in Settings.* (opens Settings → Funds with the manual form).
* Add fund in the top bar opens the same search in a small window instead of Settings.
* Every new text in `en.ftl` and `sv.ftl`.

## Non-goals

* No change to Settings → Funds: its search, the fund editor and manual entry stay.
* No fund type, category or other per-result details.
* No change to how the engine picks holdings or NAV sources.

## Anti-goals

* Adding a fund must never show the fund editor or any technical field.
* A typo or slow network must never block the window (requests stay on the lookup's background thread).

## Constraints

* `CLAUDE.md` rules; config writes through `ConfigDocument` (`upsert_fund`, `save`), then `EngineHandle::reload`.
* Avanza is unofficial: failures become a message, never a panic. Searches while typing must not flood it: only the
  latest query runs once the previous request is done.

## Approaches

1. **One shared quick-search widget (chosen).** A small module draws the box, results and messages and does the
   add-and-save; the empty window and the Add fund window both use it. One place to test, same behaviour in both.
2. **Reuse Settings' Funds tab for Add fund**, only the empty window gets the new box. Less code, but two different
   ways to add a fund and Add fund still lands in the technical form.
3. **Put the search in the left fund panel** as the spec's wording suggests. The panel is narrow (260–480 px); the
   large box reads better centred in the empty window, so the panel is hidden instead.

## Left to the builder

* Module layout and names, the exact sizes and spacing within `theme.rs`.
* How the latest-query-wins rule is implemented on top of `Lookup`.
* The size and placement of the Add fund window.
