# What to list an item at

An item's page starts with three prices to list it at, fast, typical and patient, the way
in-game helpers such as TSM or Goldwright suggest them, but from the hourly snapshots rather
than a scan. This explains how they're made and what they can't know.
(`zesquad_core::pricing`, laid out in `http/presenters/auctions/selling.rs`.)

## The model

Commodities are bought by quantity, cheapest first and, at one price, newest first (last in,
first out: Forever's answer to undercutting by a copper; see Auction houses in
`battlenet-api.md`). A listing that matches a price on sale goes to the front of it, and sells
once every unit under it is bought. So two things decide how long a listing waits:

- **What's ahead of it**: the units on sale under its price now. The house's latest dump has
  every auction (kept packed to estimate sales, see *Sales* in `architecture.md`), so the page reads
  the item's auctions from it and stacks them into a **ladder**: each price, its units, and how
  many are cheaper.
- **How fast buyers get through them**: the item's units bought an hour, from the sales
  estimated over the two weeks of snapshots kept, once six hours are compared.

`n` units ahead at `r` an hour is about `n / r` hours.

## The three prices

Each price matches a step of the ladder, the dearest step buyers would reach within a time.
Matching is enough: the newest listing at a price sells first, so a copper under would only
give the copper away.

| Pace | Waits behind at most | Reads as |
|------|----------------------|----------|
| Fast | an hour of buying | gone this session |
| Typical | eight hours | gone by tomorrow |
| Patient | a day | the most it's likely to fetch |

- **Never dearer than buyers pay.** Each comparison of two dumps records the dearest unit that
  sold (`auction_sales.high`): for a commodity, how far up the ladder buying reached that hour.
  Steps above most hours' reach (the 90th percentile over two weeks) are someone's wishful
  listing, and a target only for nobody, so they're left out. Without it a slow day's patient
  price would match a 9g listing of a 1s item. When every listing is above it, nothing is
  suggested: the ladder shows what's on sale, but no price there is one buyers pay.
- **Without sales known**, only the fast price: matching the cheapest is the one thing that's
  sure to put a listing first in line.
- Two paces landing on the same step show once, with a line saying why the other is missing:
  buyers don't get through the units under the next step in its time, the next step is above
  the reach, or nothing dearer is on sale.
- **A vendor paying as much** as a sale leaves after the house's 5% cut is said: listing for
  less only costs the deposit.

Under the prices, the ladder: its ten cheapest steps, then only the picks' steps, with a line
for each run left out between them (its units and prices), so a pick far up the ladder still
shows. Each step says how long buyers take to reach it and which pick joins it.

## What it can't know

- **Others list after you.** The wait is the best case: a new listing under your price, or at
  it, goes ahead of you. For busy items the fast price is the safe one.
- **The sales are estimates.** A cancelled commodity auction is left out when one ahead of it
  in the buying order stayed up untouched (buying couldn't have reached it), but cancelling the
  first in line still looks like a sale, so busy items read somewhat high. Before 2026-11-30
  every cancel counted; those figures were dropped.
- **Gear isn't bought cheapest first.** Buyers pick a piece, its stats and level, and its
  estimated sales count every cancel, so none of this holds for it: an item on sale from the
  items dump gets no prices. Its panel says why, lists the five cheapest buyouts now, and the
  middle half of what most hours' gone auctions asked over the two weeks (with four hours or
  more), as a rough guide since some were cancelled.
- **Deposits aren't counted, and the cut only against a vendor.** The prices are what buyers
  pay; the house's 5% cut (Classic's) is only taken off to compare a sale with what a vendor
  pays. Neither rule is verified on Forever.
- **The house's dump is up to an hour old**, and the page says when it was made.
