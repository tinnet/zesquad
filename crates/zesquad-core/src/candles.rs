//! An item's price in one house as candles, like a trading chart: its typical price (the
//! median) opening and closing each hour, day or week, with the units sold under it. Laid out
//! as SVG on the server, like [`crate::sparkline`], so the page needs no script.

use crate::archive::Utc;
use crate::auctions::{self, DAY};

/// Seconds in a week.
pub const WEEK: i64 = 7 * DAY;

/// How much time a candle covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    Hour,
    Day,
    Week,
}

impl Resolution {
    pub const ALL: [Self; 3] = [Self::Hour, Self::Day, Self::Week];

    /// From the page's `?res=`; hourly when missing or unknown.
    #[must_use]
    pub fn parse(s: Option<&str>) -> Self {
        match s {
            Some("day") => Self::Day,
            Some("week") => Self::Week,
            _ => Self::Hour,
        }
    }

    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Self::Hour => "hour",
            Self::Day => "day",
            Self::Week => "week",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Hour => "Hourly",
            Self::Day => "Daily",
            Self::Week => "Weekly",
        }
    }

    /// How far back the chart goes: a week of hourly candles (snapshots are kept two weeks).
    #[must_use]
    pub fn span(self) -> i64 {
        match self {
            Self::Hour => 7 * DAY,
            Self::Day => 90 * DAY,
            Self::Week => 104 * WEEK,
        }
    }

    /// When the candle `at` falls in starts: on the hour, at midnight UTC, or on Monday.
    #[must_use]
    pub fn start(self, at: i64) -> i64 {
        // The epoch was a Thursday; four days later was a Monday.
        const MONDAY: i64 = 4 * DAY;
        match self {
            Self::Hour => at.div_euclid(3_600) * 3_600,
            Self::Day => at.div_euclid(DAY) * DAY,
            Self::Week => (at - MONDAY).div_euclid(WEEK) * WEEK + MONDAY,
        }
    }

    /// A candle's time for people, in full for its tooltip: `Tue 24 Nov 14:00`, `Tue 24 Nov`,
    /// `week of Mon 23 Nov`.
    #[must_use]
    pub fn describe(self, start: i64) -> String {
        let day = auctions::day_label(auctions::day(start));
        match self {
            Self::Hour => format!("{day} {:02}:00", Utc::from_unix(start).hour),
            Self::Day => day,
            Self::Week => format!("week of {day}"),
        }
    }

    /// A candle's time on the axis, short: `Tue 14:00`, `24 Nov`.
    #[must_use]
    fn tick(self, start: i64) -> String {
        let day = auctions::day_label(auctions::day(start));
        match self {
            Self::Hour => {
                let weekday = day.split(' ').next().unwrap_or_default();
                format!("{weekday} {:02}:00", Utc::from_unix(start).hour)
            }
            Self::Day | Self::Week => day.split_once(' ').map_or(day.clone(), |(_, d)| d.into()),
        }
    }
}

/// One price reading of an item in a house: a snapshot, or a condensed day standing for its
/// snapshots once they're gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    pub at: i64,
    /// The typical price: the snapshot's median, or the day's median of medians.
    pub median: u64,
    /// How low and high the typical price went: the median itself for a snapshot, the
    /// lowest and highest of its snapshots' medians for a day.
    pub low: u64,
    pub high: u64,
    /// The cheapest listing.
    pub lowest: u64,
    /// Units on sale.
    pub quantity: u64,
}

/// An hour, day or week of an item's price.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candle {
    pub start: i64,
    /// The close before, or the first reading's for the first candle.
    pub open: u64,
    /// The highest and lowest typical price, the open included.
    pub high: u64,
    pub low: u64,
    /// The last reading's typical price.
    pub close: u64,
    /// The cheapest listing seen.
    pub lowest: u64,
    /// Units on sale at the last reading (on average over the day, for a condensed one).
    pub quantity: u64,
    /// Units sold, estimated (see [`crate::sales`]).
    pub sold: u64,
}

/// `readings` and `sales` (time, units sold) as candles of `res`, oldest first. A candle is
/// made only where there were readings; sales in a stretch without any are left out.
#[must_use]
pub fn candles(readings: &[Reading], sales: &[(i64, u64)], res: Resolution) -> Vec<Candle> {
    let mut readings = readings.to_vec();
    readings.sort_by_key(|r| r.at);
    let mut out: Vec<Candle> = Vec::new();
    for group in readings.chunk_by(|a, b| res.start(a.at) == res.start(b.at)) {
        let start = res.start(group[0].at);
        let open = out.last().map_or(group[0].median, |c| c.close);
        let last = group[group.len() - 1];
        out.push(Candle {
            start,
            open,
            high: group.iter().map(|r| r.high).fold(open, u64::max),
            low: group.iter().map(|r| r.low).fold(open, u64::min),
            close: last.median,
            lowest: group.iter().map(|r| r.lowest).min().unwrap_or(last.lowest),
            quantity: last.quantity,
            sold: 0,
        });
    }
    for &(at, units) in sales {
        let start = res.start(at);
        if let Ok(i) = out.binary_search_by_key(&start, |c| c.start) {
            out[i].sold += units;
        }
    }
    out
}

/// A line across the chart: where it is, and its label.
#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    pub pos: f64,
    pub label: String,
}

/// How close to a chart's end a label along its bottom is held inside it: about half the
/// widest one (`Tue 19:00`), in the chart's pixels.
const LABEL_HALF: f64 = 30.0;

impl Tick {
    /// The SVG `text-anchor` for this tick's label along the bottom of a chart `width` wide:
    /// centred under it, but flush with an end it would stick out of.
    #[must_use]
    pub fn anchor(&self, width: f64) -> &'static str {
        if self.pos < LABEL_HALF {
            "start"
        } else if self.pos > width - LABEL_HALF {
            "end"
        } else {
            "middle"
        }
    }
}

/// A candle laid out: its slot across the chart, the body and wick in the price pane and the
/// bar in the volume pane, in pixels from the top left. (Units on sale are one line,
/// [`Chart::supply`].)
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    /// The slot's left edge and width, for hovering.
    pub slot_x: f64,
    pub slot_w: f64,
    /// The candle's middle, for its wick.
    pub x: f64,
    /// The body's left edge and width.
    pub body_x: f64,
    pub body_w: f64,
    pub body_y: f64,
    pub body_h: f64,
    pub wick_top: f64,
    pub wick_bottom: f64,
    /// It closed at or above where it opened.
    pub up: bool,
    pub vol_y: f64,
    pub vol_h: f64,
}

/// The chart's size, in pixels: three panes, one under the other, prices, units on sale and
/// units sold, each measure on its own scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    /// The plot's width; the labels go to the right of it.
    pub plot_w: f64,
    pub price_h: f64,
    /// Between two panes.
    pub gap: f64,
    pub supply_h: f64,
    pub volume_h: f64,
}

impl Size {
    #[must_use]
    pub fn supply_top(self) -> f64 {
        self.price_h + self.gap
    }

    #[must_use]
    pub fn supply_bottom(self) -> f64 {
        self.supply_top() + self.supply_h
    }

    #[must_use]
    pub fn volume_top(self) -> f64 {
        self.supply_bottom() + self.gap
    }

    #[must_use]
    pub fn bottom(self) -> f64 {
        self.volume_top() + self.volume_h
    }
}

/// Candles laid out to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Chart {
    pub bars: Vec<Bar>,
    /// Price levels, top to bottom.
    pub prices: Vec<Tick>,
    /// Times along the bottom.
    pub times: Vec<Tick>,
    /// The last close, marked across the chart like a trading chart's price line.
    pub last: Tick,
    /// The most sold in one candle, the volume pane's top; 0 when none sold.
    pub most_sold: u64,
    /// Units on sale through each candle's middle, an SVG path, and the same closed along the
    /// pane's bottom to fill under it.
    pub supply: String,
    pub supply_area: String,
    /// The most on sale at one candle, the supply pane's top.
    pub most_on_sale: u64,
}

/// Lays `candles` out side by side, each the same width, gaps in time left out like a
/// trading chart. Prices fill the price pane between round levels just outside their
/// range; units on sale and units sold each fill their pane from zero up. `None` without
/// candles.
#[must_use]
#[allow(clippy::cast_precision_loss)] // pixels: a candle count or price far below 2^52
pub fn chart(candles: &[Candle], res: Resolution, size: Size) -> Option<Chart> {
    let lo = candles.iter().map(|c| c.low).min()?;
    let hi = candles.iter().map(|c| c.high).max()?;
    let (bottom, top, step) = levels(lo, hi);
    let y = |price: u64| {
        let t = (top - price) as f64 / (top - bottom).max(1) as f64;
        round(t * size.price_h)
    };
    let slot = size.plot_w / candles.len() as f64;
    let body_w = round((slot * 0.7).clamp(1.0, 14.0));
    let most_sold = candles.iter().map(|c| c.sold).max().unwrap_or(0);
    let bars: Vec<Bar> = candles
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let slot_x = i as f64 * slot;
            let x = round(slot_x + slot / 2.0);
            let (body_top, body_bottom) = (y(c.open.max(c.close)), y(c.open.min(c.close)));
            let vol_h = if most_sold == 0 {
                0.0
            } else {
                round(c.sold as f64 / most_sold as f64 * size.volume_h)
            };
            Bar {
                slot_x: round(slot_x),
                slot_w: round(slot),
                x,
                body_x: round(x - body_w / 2.0),
                body_w,
                body_y: body_top,
                // A flat candle still shows as a line.
                body_h: (body_bottom - body_top).max(1.0),
                wick_top: y(c.high),
                wick_bottom: y(c.low),
                up: c.close >= c.open,
                vol_y: round(size.bottom() - vol_h),
                vol_h,
            }
        })
        .collect();
    let prices = (0..=(top - bottom) / step)
        .map(|n| top - n * step)
        .map(|p| Tick {
            pos: y(p),
            label: auctions::money(round_price(p)),
        })
        .collect();
    // A label about every 120 pixels (six across 720), evenly spaced, starting with the first
    // candle.
    let every = candles.len().div_ceil(time_labels(size.plot_w)).max(1);
    let times = candles
        .iter()
        .enumerate()
        .step_by(every)
        .map(|(i, c)| Tick {
            pos: round((i as f64 + 0.5) * slot),
            label: res.tick(c.start),
        })
        .collect();
    let most_on_sale = candles.iter().map(|c| c.quantity).max().unwrap_or(0);
    let points: Vec<String> = candles
        .iter()
        .zip(&bars)
        .map(|(c, b): (&Candle, &Bar)| {
            let h = if most_on_sale == 0 {
                0.0
            } else {
                c.quantity as f64 / most_on_sale as f64 * size.supply_h
            };
            format!("{},{}", b.x, round(size.supply_bottom() - h))
        })
        .collect();
    let supply = format!("M{}", points.join(" L"));
    let (first_x, last_x) = (bars[0].x, bars[bars.len() - 1].x);
    let floor = size.supply_bottom();
    let supply_area = format!(
        "M{first_x},{floor} L{} L{last_x},{floor} Z",
        points.join(" L")
    );
    let close = candles[candles.len() - 1].close;
    Some(Chart {
        bars,
        prices,
        times,
        last: Tick {
            pos: y(close),
            label: auctions::money(close),
        },
        most_sold,
        supply,
        supply_area,
        most_on_sale,
    })
}

/// How many times fit along a plot `plot_w` wide: one about every 120 pixels, at least two.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a small positive count
fn time_labels(plot_w: f64) -> usize {
    ((plot_w / 120.0).round() as usize).max(2)
}

/// The price pane's bottom, top and the step between its levels: round numbers (1, 2 or 5
/// times a power of ten, in copper) with `lo` and `hi` between the outer ones, about four
/// steps apart. A single price gets a level either side of it.
fn levels(lo: u64, hi: u64) -> (u64, u64, u64) {
    let step = nice((hi - lo).div_ceil(4).max(lo / 10).max(1));
    let bottom = lo / step * step;
    let top = hi.div_ceil(step) * step;
    if top == bottom {
        (bottom.saturating_sub(step), top + step, step)
    } else {
        (bottom, top, step)
    }
}

/// The smallest of 1, 2 or 5 times a power of ten that is at least `n`.
fn nice(n: u64) -> u64 {
    let mut magnitude = 1u64;
    loop {
        for m in [1, 2, 5] {
            let candidate = m * magnitude;
            if candidate >= n {
                return candidate;
            }
        }
        magnitude = magnitude.saturating_mul(10);
    }
}

/// A price level's label: copper only below a gold, like [`auctions::Money::brief`].
fn round_price(p: u64) -> u64 {
    if p < 10_000 { p } else { (p + 50) / 100 * 100 }
}

/// To a tenth of a pixel, which keeps the markup short.
fn round(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const HOUR: i64 = 3_600;

    fn reading(at: i64, median: u64) -> Reading {
        Reading {
            at,
            median,
            low: median,
            high: median,
            lowest: median / 2,
            quantity: median,
        }
    }

    #[test]
    fn resolutions_parse_and_start_on_the_hour_day_and_monday() {
        assert_eq!(Resolution::parse(None), Resolution::Hour);
        assert_eq!(Resolution::parse(Some("x")), Resolution::Hour);
        for r in Resolution::ALL {
            assert_eq!(Resolution::parse(Some(r.slug())), r);
        }
        // Sun 29 Nov 2026 13:45 UTC.
        let at = 1_795_959_900;
        assert_eq!(
            Resolution::Hour.describe(Resolution::Hour.start(at)),
            "Sun 29 Nov 13:00"
        );
        assert_eq!(
            Resolution::Day.describe(Resolution::Day.start(at)),
            "Sun 29 Nov"
        );
        assert_eq!(
            Resolution::Week.describe(Resolution::Week.start(at)),
            "week of Mon 23 Nov"
        );
        assert_eq!(
            Resolution::Hour.tick(Resolution::Hour.start(at)),
            "Sun 13:00"
        );
        assert_eq!(Resolution::Week.tick(Resolution::Week.start(at)), "23 Nov");
    }

    #[test]
    fn a_candle_opens_at_the_close_before_and_spans_its_readings() {
        let day = 20_000 * DAY;
        let readings = [
            reading(day + 3 * HOUR, 120),
            reading(day + HOUR, 100),
            reading(day + 2 * HOUR, 80),
            reading(day + DAY + HOUR, 150),
        ];
        let sales = [
            (day + HOUR, 3),
            (day + 2 * HOUR, 4),
            (day + DAY, 5),
            (day - DAY, 9),
        ];
        let got = candles(&readings, &sales, Resolution::Day);
        assert_eq!(
            got,
            [
                Candle {
                    start: day,
                    open: 100,
                    high: 120,
                    low: 80,
                    close: 120,
                    lowest: 40,
                    quantity: 120,
                    sold: 7,
                },
                Candle {
                    start: day + DAY,
                    open: 120,
                    high: 150,
                    low: 120,
                    close: 150,
                    lowest: 75,
                    quantity: 150,
                    sold: 5,
                },
            ]
        );
        // Hourly, each snapshot is a candle of its own.
        let hourly = candles(&readings, &sales, Resolution::Hour);
        let ohlc: Vec<_> = hourly
            .iter()
            .map(|c| (c.open, c.high, c.low, c.close))
            .collect();
        assert_eq!(
            ohlc,
            [
                (100, 100, 100, 100),
                (100, 100, 80, 80),
                (80, 120, 80, 120),
                (120, 150, 120, 150)
            ]
        );
    }

    #[test]
    fn a_condensed_day_has_wicks_from_its_lowest_and_highest_median() {
        let day = 20_000 * DAY;
        let readings = [
            Reading {
                low: 90,
                high: 130,
                ..reading(day, 100)
            },
            reading(day + DAY, 110),
        ];
        let ohlc: Vec<_> = candles(&readings, &[], Resolution::Week)
            .iter()
            .chain(&candles(&readings, &[], Resolution::Day))
            .map(|c| (c.open, c.high, c.low, c.close))
            .collect();
        // 4 Oct 2024 was a Friday: a week of both days, then each day.
        assert_eq!(
            ohlc,
            [
                (100, 130, 90, 110),
                (100, 130, 90, 100),
                (100, 110, 100, 110)
            ]
        );
    }

    #[test]
    fn levels_are_round_and_around_the_prices() {
        assert_eq!(levels(80, 150), (80, 160, 20));
        assert_eq!(levels(10_000, 10_000), (9_000, 11_000, 1_000));
        assert_eq!(levels(0, 0), (0, 1, 1));
        assert_eq!(levels(123_456, 130_000), (120_000, 140_000, 20_000));
    }

    #[test]
    fn the_chart_puts_dear_up_and_sales_on_the_bottom() {
        let day = 20_000 * DAY;
        let c = candles(
            &[reading(day, 100), reading(day + DAY, 200)],
            &[(day, 2), (day + DAY, 4)],
            Resolution::Day,
        );
        let size = Size {
            plot_w: 100.0,
            price_h: 100.0,
            gap: 10.0,
            supply_h: 30.0,
            volume_h: 20.0,
        };
        let chart = chart(&c, Resolution::Day, size).unwrap();
        // 100c-200c: levels every 50c (1s 50c and 2s are labelled).
        let labels: Vec<&str> = chart.prices.iter().map(|t| t.label.as_str()).collect();
        assert_eq!(labels, ["2s", "1s 50c", "1s"]);
        let [first, second] = chart.bars[..] else {
            panic!("two bars")
        };
        assert_eq!((first.x, second.x), (25.0, 75.0));
        assert!(second.up && second.body_y < first.body_y);
        assert_eq!((second.body_y, second.body_h), (0.0, 100.0));
        assert_eq!((second.vol_y, second.vol_h), (150.0, 20.0));
        assert_eq!((first.vol_y, first.vol_h), (160.0, 10.0));
        // On sale: 100 then 200 (the readings' quantity is their median), from 0 at 140 up.
        assert_eq!(chart.most_on_sale, 200);
        assert_eq!(chart.supply, "M25,125 L75,110");
        assert_eq!(chart.supply_area, "M25,140 L25,125 L75,110 L75,140 Z");
        assert_eq!(chart.most_sold, 4);
        assert_eq!(
            chart.last,
            Tick {
                pos: 0.0,
                label: "2s".into()
            }
        );
        assert_eq!(chart.times[0].label, "4 Oct");
        assert_eq!(super::chart(&[], Resolution::Day, size), None);
    }

    #[test]
    fn labels_at_the_ends_stay_inside() {
        let at = |pos| Tick {
            pos,
            label: "Tue 19:00".into(),
        };
        assert_eq!(at(4.0).anchor(720.0), "start");
        assert_eq!(at(360.0).anchor(720.0), "middle");
        assert_eq!(at(710.0).anchor(720.0), "end");
    }

    proptest! {
        #[test]
        fn the_chart_stays_inside_its_panes(
            prices in prop::collection::vec((0u64..10_000_000, 0u64..500), 1..200),
        ) {
            let readings: Vec<Reading> = prices
                .iter()
                .enumerate()
                .map(|(i, &(p, _))| reading(i64::try_from(i).unwrap() * HOUR, p))
                .collect();
            let sales: Vec<(i64, u64)> = prices
                .iter()
                .enumerate()
                .map(|(i, &(_, s))| (i64::try_from(i).unwrap() * HOUR, s))
                .collect();
            let c = candles(&readings, &sales, Resolution::Hour);
            prop_assert_eq!(c.len(), prices.len());
            for w in c.windows(2) {
                prop_assert_eq!(w[1].open, w[0].close);
            }
            let size = Size { plot_w: 600.0, price_h: 200.0, gap: 8.0, supply_h: 40.0, volume_h: 50.0 };
            let chart = chart(&c, Resolution::Hour, size).unwrap();
            for b in &chart.bars {
                prop_assert!(b.wick_top <= b.body_y + 0.1 && b.body_y >= 0.0);
                prop_assert!(b.body_y + b.body_h <= size.price_h + 1.0);
                prop_assert!(b.wick_bottom <= size.price_h);
                prop_assert!(b.vol_y >= size.volume_top() - 0.1 && b.vol_y + b.vol_h <= size.bottom() + 0.1);
                prop_assert!(b.body_x >= -0.1 && b.body_x + b.body_w <= size.plot_w + 1.0);
            }
            prop_assert!(chart.prices.len() >= 2 && chart.prices.len() <= 7);
            // Five times across 600 pixels, three across a phone's 320.
            prop_assert!(!chart.times.is_empty() && chart.times.len() <= 5);
            let narrow = Size { plot_w: 320.0, ..size };
            let times = super::chart(&c, Resolution::Hour, narrow).unwrap().times.len();
            prop_assert!((1..=3).contains(&times));
            for point in chart.supply.trim_start_matches('M').split(" L") {
                let y: f64 = point.split_once(',').unwrap().1.parse().unwrap();
                prop_assert!(y >= size.supply_top() - 0.1 && y <= size.supply_bottom() + 0.1, "{y}");
            }
        }
    }
}
