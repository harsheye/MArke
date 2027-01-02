// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::sync::Arc;

use gpui::{
    Axis, Bounds, Context, MouseButton, MouseDownEvent, Pixels, Point, UniformListScrollHandle,
    Window, point, prelude::*, px,
};

use super::selection::selection_modifiers;
use super::{Explorer, ViewMode, layout};
use crate::prefs::Col;
use crate::press_guard::is_double_click;
use crate::theme;

mod drawn;

pub(crate) use drawn::{
    Ground, ListBounds, Marquee, MarqueeList, Tiles, beside_text, drawn_height, lines_between,
    lines_on_screen, select_hits,
};

impl MarqueeList for Explorer {
    type Row = usize;

    fn marquee(&self) -> Option<&Marquee<usize>> {
        self.marquee.as_ref()
    }

    fn marquee_mut(&mut self) -> &mut Option<Marquee<usize>> {
        &mut self.marquee
    }

    fn list_bounds(&self) -> &ListBounds {
        &self.list_bounds
    }

    fn ground(&self) -> Ground {
        Ground {
            bounds: self.list_bounds.get(),
            rows: self.marquee_origin(),
            scroll: self.marquee_list().0.borrow().base_handle.clone(),
            strip: self.strip_back(),
            sideways: self.flow_active(),
        }
    }

    fn select_in_area(&mut self, area: Bounds<Pixels>, base: Vec<Arc<str>>, toggle: bool) {
        if self.search.mode {
            self.apply_search_marquee(area, base, toggle);
            return;
        }
        let Some(view) = self.view() else {
            return;
        };
        let len = view.len();
        let hits = if self.photos_active() {
            self.photo_marquee(area)
        } else if self.flow_active() {
            self.flow_marquee(area, len)
        } else if self.view_mode == ViewMode::Icons {
            self.marquee_tiles(area, len)
        } else {
            self.marquee_rows(area, len, |row| self.item_at_row(row))
        };
        let (selection, cursor) = (&mut self.selection, &mut self.cursor);
        select_hits(selection, &view, cursor, &hits, base, toggle);
    }

    fn drew_from_row(&mut self) {
        self.press.after_marquee = true;
        self.press.on_release = None;
        self.press.rename = None;
    }

    fn takes_finger(&self, start: Point<Pixels>, axis: Axis, cx: &Context<Self>) -> bool {
        let above = self.columns_active() && start.x < self.marquee_origin().x;
        self.marquee_allowed()
            && !above
            && super::tagging::carried(cx).is_none()
            && !self.finger_scrolls(axis)
    }
}

impl Explorer {
    pub(super) const fn marquee_list(&self) -> &UniformListScrollHandle {
        if self.search.mode {
            &self.search.scroll
        } else {
            &self.scroll
        }
    }

    fn scroll_offset(&self) -> Point<Pixels> {
        self.marquee_list().0.borrow().base_handle.offset()
    }

    fn marquee_allowed(&self) -> bool {
        self.model.is_some() && self.renaming.is_none()
    }

    fn marquee_origin(&self) -> Point<Pixels> {
        let origin = self.list_bounds.get().origin;
        if self.columns_active() {
            origin + point(self.current_column_left(), theme::s_4())
        } else {
            origin
        }
    }

    pub(super) fn own_press(
        button: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        button.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, _, _| this.press.row = true),
        )
    }

    pub(super) fn on_list_left_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.press.row) || !self.marquee_allowed() {
            return;
        }
        if super::tagging::carried(cx).is_some() {
            return;
        }
        if self.columns_active() && event.position.x < self.marquee_origin().x {
            return;
        }
        let additive = selection_modifiers(event.modifiers).control;
        let base = if self.search.mode {
            self.search_marquee_base(additive)
        } else {
            self.drop_level_pick();
            if !additive {
                self.selection.clear();
                self.cursor = None;
            }
            self.selection.names().cloned().collect()
        };
        self.start_marquee(event.position, base, additive, None);
        cx.notify();
    }

    pub(super) fn blank_press_base(
        &self,
        ix: usize,
        on_name: bool,
        event: &MouseDownEvent,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Vec<Arc<str>>> {
        let selected = if self.search.mode {
            self.hit_ix_selected(ix)
        } else {
            self.view()
                .and_then(|v| v.get(ix).map(|e| self.selection.contains(&e.name)))
                .unwrap_or(false)
        };
        let blank = || {
            crate::touch_hold::swiped(cx)
                || self.press_on_blank(ix, on_name, event.position, window)
        };
        // Shift-drag can start on a file, even when the row is already selected.
        let stretch = cfg!(target_os = "macos") && event.modifiers.shift;
        if !self.marquee_allowed()
            || (!stretch && (selected || is_double_click(event.click_count) || !blank()))
        {
            return None;
        }
        Some(if selection_modifiers(event.modifiers).control {
            self.selection.names().cloned().collect()
        } else {
            Vec::new()
        })
    }

    pub(super) fn row_drags(&self, ix: usize) -> bool {
        self.marquee.as_ref().is_none_or(|m| !m.is_from(&ix))
    }

    fn press_on_blank(
        &self,
        ix: usize,
        on_name: bool,
        position: Point<Pixels>,
        window: &Window,
    ) -> bool {
        let columns = self.columns_active();
        let details = self.view_mode == ViewMode::Details && !self.search.mode;
        let flow = self.list_flow.laid().filter(|_| self.flow_active());
        if on_name || !(columns || details || flow.is_some()) {
            return false;
        }
        let Some(view) = self.view() else {
            return false;
        };
        let Some(entry) = view.get(ix) else {
            return false;
        };
        let in_list = position.x - self.marquee_origin().x - self.scroll_offset().x;
        let row_x = match flow {
            Some(flow) => match flow.in_cell(in_list) {
                Some(x) => x,
                None => return true,
            },
            None => in_list - theme::list_inset(),
        };
        let x = row_x - layout::row_pad_l();
        if x < px(0.) {
            return true;
        }
        let depth = self.tree_active().then(|| self.tree_row(ix).depth);
        let lead = self.name_lead(depth);
        if x < lead {
            return x < lead - layout::col_gap() - theme::icon();
        }
        let Some(cols) = self.measured.cols.filter(|_| details) else {
            return true;
        };
        let text_w = |text: &str, size: Pixels| {
            super::details::text_width(window, text, size, gpui::FontWeight::NORMAL)
        };
        let cells = self
            .detail_columns()
            .map(|col| (col, self.col_width(col), col == Col::Size));
        beside_text(x - cols.name, layout::col_gap(), cells, |col| {
            self.cell_text_width(col, entry, &text_w)
        })
    }

    fn marquee_tiles(&self, mut area: Bounds<Pixels>, len: usize) -> Vec<usize> {
        area.origin.y -= theme::s_4();
        let tile = self.tile();
        let groups = self.grid_groups();
        let line = groups
            .as_ref()
            .map_or(tile.h, |_| super::groups::slot_height(tile.h));
        let tiles = Tiles {
            across: self.measured.grid_cols,
            left: self.measured.grid_left,
            width: tile.w,
            gap: self.measured.grid_gap,
            line: self.laid_out_item_height(line),
        };
        let Some(groups) = groups else {
            return tiles.hits(area, len);
        };
        let slots = lines_between(area.top(), area.bottom(), tiles.line);
        if slots.is_empty() {
            return Vec::new();
        }
        let columns = tiles.columns(area.left(), area.right());
        groups
            .rows_in_slots(slots.start, slots.end - 1)
            .flat_map(|range| {
                let hit = columns.clone().map(move |column| range.start + column);
                hit.filter(move |ix| range.contains(ix))
            })
            .collect()
    }

    pub(super) fn laid_out_row_height(&self) -> Pixels {
        self.laid_out_item_height(self.row_height())
    }

    fn laid_out_item_height(&self, computed: Pixels) -> Pixels {
        drawn_height(self.marquee_list(), self.measured.laid_items, computed)
    }

    pub(super) fn marquee_rows(
        &self,
        area: Bounds<Pixels>,
        len: usize,
        item: impl Fn(usize) -> Option<usize>,
    ) -> Vec<usize> {
        let left = theme::list_inset();
        let overlaps = area.right() >= left
            && self
                .measured
                .cols
                .is_none_or(|c| area.left() <= left + c.row);
        if !overlaps {
            return Vec::new();
        }
        lines_between(area.top(), area.bottom(), self.laid_out_row_height())
            .filter_map(item)
            .take_while(|&ix| ix < len)
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn list_bounds_for_test(&self) -> Bounds<Pixels> {
        self.list_bounds.get()
    }

    #[cfg(test)]
    pub(crate) const fn grid_left_for_test(&self) -> Pixels {
        self.measured.grid_left
    }

    #[cfg(test)]
    pub(crate) const fn marquee_started_for_test(&self) -> bool {
        self.marquee.is_some()
    }

    #[cfg(test)]
    pub(crate) fn list_scroll_for_test(&self) -> Point<Pixels> {
        self.scroll.0.borrow().base_handle.offset()
    }

    #[cfg(test)]
    pub(crate) fn list_scroll_max_for_test(&self) -> Point<Pixels> {
        self.scroll.0.borrow().base_handle.max_offset()
    }

    #[cfg(test)]
    pub(crate) fn header_offset_for_test(&self) -> Option<Pixels> {
        self.measured.header_x.get()
    }

    #[cfg(test)]
    pub(crate) fn set_list_scroll_for_test(&self, top: Pixels) {
        let state = self.scroll.0.borrow();
        state
            .base_handle
            .set_offset(gpui::point(Pixels::ZERO, -top));
    }
}
