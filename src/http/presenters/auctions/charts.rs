//! An item's charts, laid out: its price as candles, and its hours of the day.

use serde::Serialize;
use zesquad_core::time_of_day::{self, Zone};
use zesquad_core::{auctions, candles, market};

use super::Coins;
use super::drawings::{Band, Both, Candles, Heat, Room};

/// The candles laid out, with what the page says about them.
#[derive(Serialize)]
pub struct ItemChart {
    #[serde(flatten)]
    drawn: Both<Candles>,
    /// The supply and volume panes' tops, short: `1.2k on sale`, `35 sold`.
    on_sale: String,
    sold: String,
    /// Each candle's tooltip, in the bars' order.
    tips: Vec<String>,
    /// The last [`FIGURE_CANDLES`] candles' figures as a table, newest first.
    figures: Vec<CandleFigures>,
    /// Candles in all.
    candles: usize,
}

/// A candle's figures, for the table under the chart: what its tooltip says, for keyboards,
/// touch and screen readers.
#[derive(Serialize)]
struct CandleFigures {
    /// When it starts, UTC: `Tue 24 Nov 14:00`.
    when: String,
    open: Coins,
    high: Coins,
    low: Coins,
    close: Coins,
    lowest: Coins,
    on_sale: u64,
    sold: u64,
}

/// Candles in the figures table: a day of hourly ones.
const FIGURE_CANDLES: usize = 24;

/// An hour of the day's figures, for the table under the time of day chart.
#[derive(Serialize)]
struct HourFigures {
    /// `04:00`.
    hour: String,
    /// The lowest listing's and the median's distance from the 24 hours around them, with
    /// their middle half: `−20%`, `−22% to −18%`; `–` and empty with too few days.
    lowest: (String, String),
    median: (String, String),
    on_sale: String,
    sold: String,
    house_sold: String,
}

/// An item's hours of the day laid out: the band chart and the heatmap, with their
/// tooltips.
#[derive(Serialize)]
pub struct HoursChart {
    /// The band chart, wide and for a phone.
    band: Option<Both<Band>>,
    /// The sold pane's tops, short: `12 sold/h`, `house 294k/h`; empty when nothing sold.
    sold: String,
    house: String,
    /// Each hour's tooltip, midnight first.
    tips: Vec<String>,
    /// Each hour's figures as a table, midnight first.
    hour_figures: Vec<HourFigures>,
    /// The heatmap, wide and for a phone.
    heat: Option<Both<Heat>>,
    /// Each cell's tooltip, in the cells' order.
    heat_tips: Vec<String>,
    /// The heatmap as a table: a row a day (its label and each hour's percentage, empty
    /// where nothing was measured), oldest first.
    heat_figures: Vec<(String, Vec<String>)>,
    /// The heatmap's scale, both ways: `±10%`.
    heat_scale: String,
}

const CHART_SIZE: candles::Size = candles::Size {
    plot_w: 720.0,
    price_h: 260.0,
    gap: 20.0,
    supply_h: 56.0,
    volume_h: 56.0,
};

/// Room right of the plot for the price labels, and under it for the times.
const LABELS: Room = Room {
    side: 76.0,
    below: 22.0,
};

/// The charts for a phone: a narrower plot, so the same labels come out larger when it's
/// scaled to the screen, with room for them a size up (`.narrow` in the stylesheet).
const NARROW_CHART_SIZE: candles::Size = candles::Size {
    plot_w: 320.0,
    price_h: 170.0,
    gap: 16.0,
    supply_h: 40.0,
    volume_h: 40.0,
};

const NARROW_HOURS_SIZE: time_of_day::Size = time_of_day::Size {
    plot_w: 320.0,
    price_h: 150.0,
    gap: 16.0,
    sold_h: 44.0,
};

const NARROW_LABELS: Room = Room {
    side: 84.0,
    below: 24.0,
};

const NARROW_HEAT_ROW_H: f64 = 17.0;
const NARROW_HEAT_LABELS: Room = Room {
    side: 72.0,
    below: 24.0,
};

const HOURS_SIZE: time_of_day::Size = time_of_day::Size {
    plot_w: 720.0,
    price_h: 200.0,
    gap: 20.0,
    sold_h: 64.0,
};

/// A heatmap row's height; the room beside it is for the days.
const HEAT_ROW_H: f64 = 20.0;

pub fn item_chart(candles: &[candles::Candle], res: candles::Resolution) -> Option<ItemChart> {
    let wide = candles::chart(candles, res, CHART_SIZE)?;
    let narrow = candles::chart(candles, res, NARROW_CHART_SIZE)?;
    let figures = candles
        .iter()
        .rev()
        .take(FIGURE_CANDLES)
        .map(|k| CandleFigures {
            when: res.describe(k.start),
            open: Coins::of(k.open),
            high: Coins::of(k.high),
            low: Coins::of(k.low),
            close: Coins::of(k.close),
            lowest: Coins::of(k.lowest),
            on_sale: k.quantity,
            sold: k.sold,
        })
        .collect();
    let tips = candles
        .iter()
        .map(|k| {
            format!(
                "{}\nopen {} · high {} · low {} · close {}\nlowest listing {} · {} on sale · {} sold",
                res.describe(k.start),
                auctions::money(k.open),
                auctions::money(k.high),
                auctions::money(k.low),
                auctions::money(k.close),
                auctions::money(k.lowest),
                k.quantity,
                k.sold,
            )
        })
        .collect();
    // Counts far below 2^52.
    #[allow(clippy::cast_precision_loss)]
    let (on_sale, sold) = (
        format!("{} on sale", market::short(wide.most_on_sale as f64)),
        format!("{} sold", market::short(wide.most_sold as f64)),
    );
    Some(ItemChart {
        drawn: Both {
            wide: Candles::new(wide, CHART_SIZE, LABELS, 18.0),
            narrow: Candles::new(narrow, NARROW_CHART_SIZE, NARROW_LABELS, 20.0),
        },
        on_sale,
        sold,
        tips,
        figures,
        candles: candles.len(),
    })
}

/// The time of day chart's figures as tables: each hour's, and the heatmap's a row a day.
/// `rate` writes a rate to so many digits.
fn hour_figures(
    p: &time_of_day::Profile,
    rate: impl Fn(Option<f64>, usize) -> String,
) -> (Vec<HourFigures>, Vec<(String, Vec<String>)>) {
    use time_of_day::percent;
    let middle = |s: Option<time_of_day::Spread>| {
        s.map_or_else(
            || ("–".to_owned(), String::new()),
            |s| {
                (
                    percent(s.mid),
                    format!("{} to {}", percent(s.low), percent(s.high)),
                )
            },
        )
    };
    let hour_figures = p
        .hours
        .iter()
        .map(|h| HourFigures {
            hour: format!("{:02}:00", h.hour),
            lowest: middle(h.lowest),
            median: middle(h.median),
            on_sale: h.on_sale.map_or_else(|| "–".to_owned(), |n| n.to_string()),
            sold: rate(h.sold, 1),
            house_sold: rate(h.house_sold, 0),
        })
        .collect();
    let heat_figures = p
        .days
        .iter()
        .map(|&day| {
            let mut hours = vec![String::new(); 24];
            for c in p.cells.iter().filter(|c| c.day == day) {
                if let Some(cell) = usize::try_from(c.hour).ok().and_then(|h| hours.get_mut(h)) {
                    *cell = percent(c.pct);
                }
            }
            (auctions::day_label(day), hours)
        })
        .collect();
    (hour_figures, heat_figures)
}

/// `rate` an hour as a sold pane's top, short, between `before` and `after`; empty when none.
fn short_rate(before: &str, rate: f64, after: &str) -> String {
    if rate > 0.0 {
        format!("{before}{}{after}", market::short(rate))
    } else {
        String::new()
    }
}

/// The hours of the day laid out, with each hour's and each cell's tooltip.
pub fn hours_chart(p: &time_of_day::Profile, zone: &Zone, now: i64) -> Option<HoursChart> {
    use time_of_day::percent;
    let band = time_of_day::band_chart(p, HOURS_SIZE);
    let heat = time_of_day::heatmap(p, HOURS_SIZE.plot_w, HEAT_ROW_H);
    if band.is_none() && heat.is_none() {
        return None;
    }
    let (sold, house) = band.as_ref().map_or_else(Default::default, |b| {
        (
            short_rate("", b.most_sold, " sold/h"),
            short_rate("house ", b.most_house, "/h"),
        )
    });
    let band = band
        .zip(time_of_day::band_chart(p, NARROW_HOURS_SIZE))
        .map(|(wide, narrow)| Both {
            wide: Band::new(wide, HOURS_SIZE, LABELS),
            narrow: Band::new(narrow, NARROW_HOURS_SIZE, NARROW_LABELS),
        });
    let spread = |s: Option<time_of_day::Spread>| {
        s.map_or_else(
            || "too few days".to_owned(),
            |s| {
                format!(
                    "{} (middle half {} to {}, {} days)",
                    percent(s.mid),
                    percent(s.low),
                    percent(s.high),
                    s.n
                )
            },
        )
    };
    let rate = |r: Option<f64>, digits: usize| {
        r.map_or_else(|| "–".to_owned(), |r| format!("{r:.digits$}"))
    };
    let tips = p
        .hours
        .iter()
        .map(|h| {
            format!(
                "{:02}:00–{:02}:59 {}\nlowest listing {}\nmedian {}\n{} on sale · {} sold an hour · house {} an hour",
                h.hour,
                h.hour,
                zone.abbrev(now),
                spread(h.lowest),
                spread(h.median),
                h.on_sale.map_or_else(|| "–".to_owned(), |n| n.to_string()),
                rate(h.sold, 1),
                rate(h.house_sold, 0),
            )
        })
        .collect();
    let (hour_figures, heat_figures) = hour_figures(p, rate);
    let heat_tips = heat.as_ref().map_or_else(Vec::new, |h| {
        h.cells
            .iter()
            .map(|c| {
                format!(
                    "{} {:02}:00 {}\nlowest listing {}, {} against the 24 hours around it",
                    auctions::day_label(c.cell.day),
                    c.cell.hour,
                    // The local time read as UTC: off by the offset, which only matters in
                    // the hours around a change of clock.
                    zone.abbrev(c.cell.day * auctions::DAY + i64::from(c.cell.hour) * 3_600),
                    auctions::money(c.cell.lowest),
                    percent(c.cell.pct),
                )
            })
            .collect()
    });
    let narrow_heat = time_of_day::heatmap(p, NARROW_HOURS_SIZE.plot_w, NARROW_HEAT_ROW_H);
    Some(HoursChart {
        sold,
        house,
        tips,
        hour_figures,
        heat_scale: heat
            .as_ref()
            .map_or_else(String::new, |h| percent(h.scale).replace('+', "±")),
        heat_tips,
        heat_figures,
        band,
        heat: heat.zip(narrow_heat).map(|(wide, narrow)| Both {
            wide: Heat::new(wide, LABELS),
            narrow: Heat::new(narrow, NARROW_HEAT_LABELS),
        }),
    })
}
