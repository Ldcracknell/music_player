use gpui::{Rgba, rgb};

pub const BG_WINDOW: u32 = 0x121214;
pub const BG_SIDEBAR: u32 = 0x18181b;
pub const BG_SURFACE: u32 = 0x1f1f23;
pub const BG_SURFACE_HOVER: u32 = 0x2a2a30;
pub const BG_ELEVATED: u32 = 0x242429;
pub const BG_BADGE: u32 = 0x2e2e36;
pub const BORDER: u32 = 0x2c2c32;

pub const ACCENT: u32 = 0xfa2d48;
pub const ACCENT_HOVER: u32 = 0xff425c;
pub const ACCENT_SOFT: u32 = 0x3b1821;

pub const TEXT_PRIMARY: u32 = 0xf5f5f7;
pub const TEXT_SECONDARY: u32 = 0xa1a1aa;
pub const TEXT_MUTED: u32 = 0x71717a;

pub const STATUS_READY: u32 = 0x22c55e;
pub const STATUS_WARN: u32 = 0xf59e0b;
pub const STATUS_ERROR: u32 = 0xef4444;

#[inline]
pub fn c(hex: u32) -> Rgba {
    rgb(hex)
}
