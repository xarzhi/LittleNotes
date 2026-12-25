//! 供 `hotkeys` / `tray` 后台消息循环共享的 Win32 消息类型与函数声明。
//!
//! 同一个 Win32 函数如果在多个模块里以不同的参数类型重复声明，Rust 会给出
//! `clashing_extern_declarations` 警告，所以把 `MSG` / `POINT` 和消息循环相关的
//! 三个函数集中放在这里供两边共用。

#![cfg(target_os = "windows")]

use std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
pub struct Msg {
    pub hwnd: *mut c_void,
    pub message: u32,
    pub wparam: usize,
    pub lparam: isize,
    pub time: u32,
    pub pt: Point,
}

#[link(name = "user32")]
unsafe extern "system" {
    pub fn GetMessageW(
        lpmsg: *mut Msg,
        hwnd: *mut c_void,
        wmsgfiltermin: u32,
        wmsgfiltermax: u32,
    ) -> i32;
    pub fn TranslateMessage(lpmsg: *const Msg) -> i32;
    pub fn DispatchMessageW(lpmsg: *const Msg) -> isize;
}
