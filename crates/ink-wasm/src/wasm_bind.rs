//! wasm 绑定层：只做类型转换，逻辑都在 engine 里。

use crate::engine::Engine;
use ink_core::ShapeKind;
use ink_geom::Affine;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(start)]
pub fn _start() {}

#[wasm_bindgen]
pub struct App {
    inner: Engine,
}

#[wasm_bindgen]
impl App {
    #[wasm_bindgen(constructor)]
    pub fn new() -> App {
        App {
            inner: Engine::new(),
        }
    }

    pub fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").to_string()
    }

    pub fn set_canvas(&mut self, w: f64, h: f64) {
        self.inner.set_canvas(w, h);
    }

    pub fn set_tool(&mut self, t: &str) {
        self.inner.set_tool(t);
    }

    pub fn tool(&self) -> String {
        self.inner.tool.name().to_string()
    }

    pub fn set_color(&mut self, hex: &str) {
        self.inner.set_color(hex);
    }

    pub fn set_width(&mut self, w: f64) {
        self.inner.set_width(w);
    }

    pub fn to_doc(&self, x: f64, y: f64) -> Vec<f64> {
        let p = self.inner.view.to_doc(x, y);
        vec![p.x, p.y]
    }

    pub fn pan(&mut self, dx: f64, dy: f64) {
        self.inner.view.pan(dx, dy);
        self.inner.dirty = true;
    }

    pub fn zoom_at(&mut self, factor: f64, x: f64, y: f64) {
        self.inner.view.zoom_at(factor, x, y);
        self.inner.dirty = true;
    }

    pub fn pointer_down(&mut self, x: f64, y: f64, pressure: f64, kind: &str, additive: bool) {
        self.inner.pointer_down(x, y, pressure, kind, additive);
    }

    pub fn pointer_move(&mut self, x: f64, y: f64, pressure: f64, kind: &str) {
        self.inner.pointer_move(x, y, pressure, kind);
    }

    pub fn pointer_up(&mut self, x: f64, y: f64) {
        self.inner.pointer_up(x, y);
    }

    /// 结束钢笔路径：closed=true 闭合，false 留开放路径
    pub fn finish_pen(&mut self, closed: bool) -> bool {
        self.inner.commit_pen(closed).is_some()
    }

    pub fn cancel_pen(&mut self) {
        self.inner.cancel_pen();
    }

    pub fn pen_active(&self) -> bool {
        self.inner.pen_active()
    }

    pub fn set_stroke_on(&mut self, on: bool) -> usize {
        self.inner.set_stroke_on(on)
    }

    pub fn set_stroke_color(&mut self, hex: &str) -> usize {
        self.inner.set_stroke_color(hex)
    }

    pub fn set_dash(&mut self, preset: u8) -> usize {
        self.inner.set_dash(preset)
    }

    pub fn set_cap(&mut self, mode: u8) -> usize {
        self.inner.set_cap(mode)
    }

    pub fn set_join(&mut self, mode: u8) -> usize {
        self.inner.set_join(mode)
    }

    pub fn stroke_to_path(&mut self) -> usize {
        self.inner.stroke_to_path()
    }

    pub fn select_all(&mut self) {
        self.inner.select_all();
    }

    pub fn pointer_cancel(&mut self) {
        self.inner.pointer_cancel();
    }

    pub fn frame(&self) -> String {
        self.inner.frame()
    }

    pub fn stats(&self) -> String {
        self.inner.stats()
    }

    pub fn undo(&mut self) -> bool {
        self.inner.undo()
    }

    pub fn redo(&mut self) -> bool {
        self.inner.redo()
    }

    pub fn delete_selected(&mut self) -> bool {
        self.inner.delete_selected()
    }

    pub fn clear_selection(&mut self) {
        self.inner.clear_selection();
    }

    pub fn select_id(&mut self, id: f64) {
        self.inner.select_id(id as u64);
    }

    pub fn select_at(&mut self, x: f64, y: f64) -> bool {
        self.inner.select_at(x, y)
    }

    pub fn nudge(&mut self, dx: f64, dy: f64) -> bool {
        self.inner.nudge_selected(dx, dy)
    }

    pub fn anchor_count(&self) -> usize {
        self.inner.anchor_count()
    }

    pub fn save_svg(&self) -> String {
        self.inner.save_svg()
    }

    pub fn load_svg(&mut self, s: &str) -> bool {
        self.inner.load_svg(s)
    }

    pub fn new_document(&mut self) {
        self.inner.new_document();
    }

    /// 演示/自检用：插入两块形状，确认渲染链路通。
    pub fn seed_demo(&mut self) {
        self.inner.add_shape_at(
            ShapeKind::Rect {
                w: 220.0,
                h: 120.0,
                rx: 12.0,
            },
            Affine::translate((80.0, 80.0)),
        );
        self.inner.add_shape_at(
            ShapeKind::Ellipse { rx: 70.0, ry: 70.0 },
            Affine::translate((480.0, 260.0)),
        );
    }

    /// 图层列表（JSON）
    pub fn layers_json(&self) -> String {
        self.inner.layers_json()
    }

    pub fn add_layer(&mut self) -> usize {
        self.inner.add_layer()
    }

    pub fn delete_layer(&mut self, index: usize) -> bool {
        self.inner.delete_layer(index)
    }

    pub fn toggle_layer(&mut self, index: usize) -> bool {
        self.inner.toggle_layer(index)
    }

    pub fn set_active_layer(&mut self, index: usize) {
        self.inner.set_active_layer(index)
    }

    pub fn raise_selected(&mut self) -> bool {
        self.inner.raise_selected()
    }

    pub fn lower_selected(&mut self) -> bool {
        self.inner.lower_selected()
    }

    pub fn move_selected_to_layer(&mut self, index: usize) -> bool {
        self.inner.move_selected_to_layer(index)
    }

    pub fn fit_view(&mut self) {
        self.inner.fit_view()
    }

    pub fn set_fill_mode(&mut self, mode: u8) {
        self.inner.set_fill_mode(mode);
    }

    pub fn set_gradient_reverse(&mut self, rev: bool) {
        self.inner.set_gradient_reverse(rev);
    }

    pub fn fill_mode(&self) -> u8 {
        self.inner.fill_mode()
    }

    pub fn xform_begin(&mut self) -> bool {
        self.inner.xform_begin()
    }

    pub fn xform_scale(&mut self, ax: f64, ay: f64, sx: f64, sy: f64) -> bool {
        self.inner.xform_scale(ax, ay, sx, sy)
    }

    pub fn xform_rotate(&mut self, cx: f64, cy: f64, deg: f64) -> bool {
        self.inner.xform_rotate(cx, cy, deg)
    }

    pub fn xform_end(&mut self) -> bool {
        self.inner.xform_end()
    }

    pub fn duplicate_selected(&mut self, dx: f64, dy: f64) -> f64 {
        match self.inner.duplicate_selected(dx, dy) {
            Some(id) => id as f64,
            None => 0.0,
        }
    }
}
