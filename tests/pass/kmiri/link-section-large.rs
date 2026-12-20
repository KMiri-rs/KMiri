//@compile-flags: -Zkmiri-toml=dev/test_utils/link-section-large.toml

//! A link section larger than the top of memory that the memory map reserves
//! for the objects KMiri makes itself (64 KiB by default), on a machine with
//! page tables, as the test array of a whole kernel is (about 500 items of 112
//! bytes). The array is part of the kernel image, as the linker lays it out.
//!
//! Expected: the 80 items of 1 KiB are walked from the start symbol to the end
//! symbol. KMiri used to place the array in that reserved memory and stopped
//! with "no room for an object".

#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM0: [u8; 1024] = [0; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM1: [u8; 1024] = [1; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM2: [u8; 1024] = [2; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM3: [u8; 1024] = [3; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM4: [u8; 1024] = [4; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM5: [u8; 1024] = [5; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM6: [u8; 1024] = [6; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM7: [u8; 1024] = [7; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM8: [u8; 1024] = [8; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM9: [u8; 1024] = [9; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM10: [u8; 1024] = [10; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM11: [u8; 1024] = [11; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM12: [u8; 1024] = [12; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM13: [u8; 1024] = [13; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM14: [u8; 1024] = [14; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM15: [u8; 1024] = [15; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM16: [u8; 1024] = [16; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM17: [u8; 1024] = [17; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM18: [u8; 1024] = [18; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM19: [u8; 1024] = [19; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM20: [u8; 1024] = [20; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM21: [u8; 1024] = [21; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM22: [u8; 1024] = [22; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM23: [u8; 1024] = [23; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM24: [u8; 1024] = [24; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM25: [u8; 1024] = [25; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM26: [u8; 1024] = [26; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM27: [u8; 1024] = [27; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM28: [u8; 1024] = [28; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM29: [u8; 1024] = [29; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM30: [u8; 1024] = [30; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM31: [u8; 1024] = [31; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM32: [u8; 1024] = [32; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM33: [u8; 1024] = [33; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM34: [u8; 1024] = [34; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM35: [u8; 1024] = [35; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM36: [u8; 1024] = [36; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM37: [u8; 1024] = [37; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM38: [u8; 1024] = [38; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM39: [u8; 1024] = [39; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM40: [u8; 1024] = [40; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM41: [u8; 1024] = [41; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM42: [u8; 1024] = [42; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM43: [u8; 1024] = [43; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM44: [u8; 1024] = [44; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM45: [u8; 1024] = [45; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM46: [u8; 1024] = [46; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM47: [u8; 1024] = [47; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM48: [u8; 1024] = [48; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM49: [u8; 1024] = [49; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM50: [u8; 1024] = [50; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM51: [u8; 1024] = [51; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM52: [u8; 1024] = [52; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM53: [u8; 1024] = [53; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM54: [u8; 1024] = [54; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM55: [u8; 1024] = [55; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM56: [u8; 1024] = [56; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM57: [u8; 1024] = [57; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM58: [u8; 1024] = [58; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM59: [u8; 1024] = [59; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM60: [u8; 1024] = [60; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM61: [u8; 1024] = [61; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM62: [u8; 1024] = [62; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM63: [u8; 1024] = [63; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM64: [u8; 1024] = [64; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM65: [u8; 1024] = [65; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM66: [u8; 1024] = [66; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM67: [u8; 1024] = [67; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM68: [u8; 1024] = [68; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM69: [u8; 1024] = [69; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM70: [u8; 1024] = [70; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM71: [u8; 1024] = [71; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM72: [u8; 1024] = [72; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM73: [u8; 1024] = [73; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM74: [u8; 1024] = [74; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM75: [u8; 1024] = [75; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM76: [u8; 1024] = [76; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM77: [u8; 1024] = [77; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM78: [u8; 1024] = [78; 1024];
#[used]
#[unsafe(link_section = ".kmiri_large")]
static ITEM79: [u8; 1024] = [79; 1024];

unsafe extern "C" {
    static __kmiri_large_start: [u8; 1024];
    static __kmiri_large_end: [u8; 1024];
}

fn main() {
    let start = &raw const __kmiri_large_start;
    let end = &raw const __kmiri_large_end;
    let count = unsafe { end.offset_from(start) };
    assert_eq!(count, 80);
    let mut seen = [false; 80];
    for i in 0..count {
        let item = unsafe { &*start.offset(i) };
        let value = item[0] as usize;
        assert!(item.iter().all(|&b| b as usize == value));
        seen[value] = true;
    }
    assert!(seen.iter().all(|&s| s));
}
