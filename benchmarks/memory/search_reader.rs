// Use the production reader even in the dependency-free static agent.
// Linux x86-64 errno.h and sys/xattr.h.
const ERANGE: i32 = 34;
const EOPNOTSUPP: i32 = 95;
const MAX_RESULT: usize = 65536;
extern "C" {
    #[link_name = "ioctl"]
    fn ctl(fd: i32, command: std::ffi::c_ulong, ...) -> i32;
    fn fgetxattr(
        fd: i32,
        name: *const std::ffi::c_char,
        value: *mut std::ffi::c_void,
        size: usize,
    ) -> isize;
}
// Both lab clients only open the known GitFS fixture.
fn can_probe(_: &std::fs::File) -> bool {
    true
}
#[path = "../../src/search/ioctl.rs"]
mod ioctl;
#[path = "../../src/search/reader.rs"]
mod reader;
