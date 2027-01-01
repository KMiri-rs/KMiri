mod common;
pub use common::start;

#[unsafe(export_name = "__kmiri_img_alpha_counter")]
pub static mut STATE: usize = 10;

#[unsafe(export_name = "__kmiri_img_alpha_adjust")]
pub extern "C" fn transform(v: usize) -> usize {
    v + 10
}
