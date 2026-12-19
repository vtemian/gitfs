// Use the production reader even in the dependency-free static agent.
// Linux x86-64 errno.h and sys/xattr.h.
const ERANGE: i32 = 34;
const MAX_RESULT: usize = 65536;
extern "C" {
    fn fgetxattr(
        fd: i32,
        name: *const std::ffi::c_char,
        value: *mut std::ffi::c_void,
        size: usize,
    ) -> isize;
}
#[path = "../../src/search/reader.rs"]
mod reader;
