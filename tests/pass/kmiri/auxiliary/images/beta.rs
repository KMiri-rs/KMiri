mod common;
pub use common::start;

#[unsafe(export_name = "__kmiri_img_beta_counter")]
pub static mut STATE: usize = 20;

#[unsafe(export_name = "__kmiri_img_beta_adjust")]
pub extern "C" fn transform(v: usize) -> usize {
    v + 20
}
