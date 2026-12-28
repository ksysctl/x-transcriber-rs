//! Declarations matching `shim/shim.cpp`.
use std::ffi::{c_char, c_int, c_void};

pub type Read = extern "C" fn(*mut c_void, *mut c_void, usize) -> usize;
pub type Eof = extern "C" fn(*mut c_void) -> bool;
pub type Progress = extern "C" fn(*mut c_void, c_int);
pub type Abort = extern "C" fn(*mut c_void) -> bool;

#[repr(C)]
pub struct Whisper {
    _opaque: [u8; 0],
}

#[repr(C)]
pub struct Parakeet {
    _opaque: [u8; 0],
}

#[repr(C)]
pub struct Token {
    pub t0: i64,
    pub t1: i64,
    pub text: *const c_char,
}

extern "C" {
    pub fn xt_silence_logs();

    pub fn xt_whisper_load(source: *mut c_void, read: Read, eof: Eof) -> *mut Whisper;
    pub fn xt_whisper_free(h: *mut Whisper);
    pub fn xt_whisper_run(
        h: *mut Whisper,
        pcm: *const f32,
        n: c_int,
        language: *const c_char,
        threads: c_int,
        progress: Progress,
        progress_data: *mut c_void,
        abort: Abort,
        abort_data: *mut c_void,
    ) -> c_int;
    pub fn xt_whisper_segments(h: *mut Whisper) -> c_int;
    pub fn xt_whisper_segment(
        h: *mut Whisper,
        i: c_int,
        t0: *mut i64,
        t1: *mut i64,
    ) -> *const c_char;

    pub fn xt_parakeet_load(source: *mut c_void, read: Read, eof: Eof) -> *mut Parakeet;
    pub fn xt_parakeet_free(h: *mut Parakeet);
    pub fn xt_parakeet_run(
        h: *mut Parakeet,
        pcm: *const f32,
        n: c_int,
        threads: c_int,
        abort: Abort,
        abort_data: *mut c_void,
    ) -> c_int;
    pub fn xt_parakeet_segments(h: *mut Parakeet) -> c_int;
    pub fn xt_parakeet_tokens(h: *mut Parakeet, segment: c_int) -> c_int;
    pub fn xt_parakeet_token(h: *mut Parakeet, segment: c_int, i: c_int) -> Token;
    pub fn xt_parakeet_piece(piece: *const c_char, out: *mut c_char, capacity: c_int) -> c_int;
}
