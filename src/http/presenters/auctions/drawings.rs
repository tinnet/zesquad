//! zesquad-core's charts as the views draw them, with the room their labels take.

use serde::Serialize;
use zesquad_core::candles::{self, Tick};
use zesquad_core::time_of_day::{self, BandChart, Heatmap};

use super::Px;

/// A chart drawn wide, and narrower for a phone, where the wide one's labels would shrink past
/// reading.
#[derive(Serialize)]
pub struct Both<T> {
    pub wide: T,
    pub narrow: T,
}

/// The room for the labels right of a plot (or left of it) and under it.
#[derive(Clone, Copy)]
pub struct Room {
    pub side: f64,
    pub below: f64,
}

/// A label along a chart's edge.
#[derive(Serialize)]
struct Label {
    pos: Px,
    text: String,
    /// Its SVG `text-anchor` along the bottom.
    anchor: &'static str,
}

/// `ticks` as labels of a chart `width` wide.
fn labels(ticks: Vec<Tick>, width: f64) -> Vec<Label> {
    ticks
        .into_iter()
        .map(|tick| Label {
            pos: Px(tick.pos),
            anchor: tick.anchor(width),
            text: tick.label,
        })
        .collect()
}

/// The candles, over units on sale and units sold.
#[derive(Serialize)]
pub struct Candles {
    /// The whole drawing, the labels included.
    width: Px,
    height: Px,
    plot_w: Px,
    /// Where the labels right of the plot start, and their room.
    label_x: Px,
    labels_w: Px,
    supply_top: Px,
    supply_bottom: Px,
    volume_top: Px,
    bottom: Px,
    prices: Vec<Label>,
    times: Vec<Label>,
    /// The last close, and the top of the box its label is in.
    last: Px,
    last_label: String,
    last_top: Px,
    /// Any candle sold some.
    any_sold: bool,
    supply: String,
    supply_area: String,
    bars: Vec<Bar>,
}

/// A candle (see [`candles::Bar`]).
#[derive(Serialize)]
struct Bar {
    up: bool,
    slot_x: Px,
    slot_w: Px,
    x: Px,
    wick_top: Px,
    wick_bottom: Px,
    body_x: Px,
    body_y: Px,
    body_w: Px,
    body_h: Px,
    sold: bool,
    vol_y: Px,
    vol_h: Px,
}

impl Candles {
    /// `last_h` is the height of the last close's box.
    pub fn new(chart: candles::Chart, size: candles::Size, room: Room, last_h: f64) -> Self {
        Self {
            width: Px(size.plot_w + room.side),
            height: Px(size.bottom() + room.below),
            plot_w: Px(size.plot_w),
            label_x: Px(size.plot_w + 6.0),
            labels_w: Px(room.side),
            supply_top: Px(size.supply_top()),
            supply_bottom: Px(size.supply_bottom()),
            volume_top: Px(size.volume_top()),
            bottom: Px(size.bottom()),
            prices: labels(chart.prices, size.plot_w),
            times: labels(chart.times, size.plot_w),
            last: Px(chart.last.pos),
            last_top: Px(chart.last.pos - last_h / 2.0),
            last_label: chart.last.label,
            any_sold: chart.most_sold > 0,
            supply: chart.supply,
            supply_area: chart.supply_area,
            bars: chart.bars.iter().map(Bar::new).collect(),
        }
    }
}

impl Bar {
    fn new(bar: &candles::Bar) -> Self {
        Self {
            up: bar.up,
            slot_x: Px(bar.slot_x),
            slot_w: Px(bar.slot_w),
            x: Px(bar.x),
            wick_top: Px(bar.wick_top),
            wick_bottom: Px(bar.wick_bottom),
            body_x: Px(bar.body_x),
            body_y: Px(bar.body_y),
            body_w: Px(bar.body_w),
            body_h: Px(bar.body_h),
            sold: bar.vol_h > 0.0,
            vol_y: Px(bar.vol_y),
            vol_h: Px(bar.vol_h),
        }
    }
}

/// The hours of the day as a band, over units sold.
#[derive(Serialize)]
pub struct Band {
    width: Px,
    height: Px,
    plot_w: Px,
    label_x: Px,
    sold_top: Px,
    bottom: Px,
    levels: Vec<Label>,
    zero: Px,
    hours: Vec<Label>,
    middle_half: String,
    median: String,
    line: String,
    house: String,
    slots: Vec<Slot>,
}

/// An hour (see [`time_of_day::Slot`]).
#[derive(Serialize)]
struct Slot {
    x: Px,
    w: Px,
    sold: bool,
    bar_x: Px,
    bar_y: Px,
    bar_w: Px,
    bar_h: Px,
}

impl Band {
    pub fn new(chart: BandChart, size: time_of_day::Size, room: Room) -> Self {
        Self {
            width: Px(size.plot_w + room.side),
            height: Px(size.bottom() + room.below),
            plot_w: Px(size.plot_w),
            label_x: Px(size.plot_w + 6.0),
            sold_top: Px(size.sold_top()),
            bottom: Px(size.bottom()),
            levels: labels(chart.levels, size.plot_w),
            zero: Px(chart.zero),
            hours: labels(chart.hours, size.plot_w),
            middle_half: chart.band,
            median: chart.median,
            line: chart.line,
            house: chart.house,
            slots: chart
                .slots
                .iter()
                .map(|slot| Slot {
                    x: Px(slot.x),
                    w: Px(slot.w),
                    sold: slot.bar_h > 0.0,
                    bar_x: Px(slot.bar_x),
                    bar_y: Px(slot.bar_y),
                    bar_w: Px(slot.bar_w),
                    bar_h: Px(slot.bar_h),
                })
                .collect(),
        }
    }
}

/// The lowest listing each hour of each day, a row a day.
#[derive(Serialize)]
pub struct Heat {
    width: Px,
    height: Px,
    /// The room left of the cells, for the days.
    left: Px,
    label_x: Px,
    /// Where the cells end and the hours' labels start.
    cells_h: Px,
    cell_w: Px,
    cell_h: Px,
    rows: Vec<Label>,
    /// Along the bottom, from the whole drawing's left.
    hours: Vec<Label>,
    cells: Vec<Cell>,
}

#[derive(Serialize)]
struct Cell {
    x: Px,
    y: Px,
    class: &'static str,
    strength: Px,
}

impl Heat {
    pub fn new(map: Heatmap, room: Room) -> Self {
        let mut hours = map.hours;
        for hour in &mut hours {
            hour.pos += room.side;
        }

        Self {
            width: Px(room.side + map.width),
            height: Px(map.height + room.below),
            left: Px(room.side),
            label_x: Px(room.side - 6.0),
            cells_h: Px(map.height),
            cell_w: Px(map.cell_w),
            cell_h: Px(map.cell_h),
            rows: labels(map.rows, map.width),
            hours: labels(hours, map.width),
            cells: map
                .cells
                .iter()
                .map(|cell| Cell {
                    x: Px(cell.x),
                    y: Px(cell.y),
                    class: cell.class,
                    strength: Px(cell.strength),
                })
                .collect(),
        }
    }
}
