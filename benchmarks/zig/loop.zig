const std = @import("std");

fn printI64(v: i64) void {
    var buf: [64]u8 = undefined;
    const s = std.fmt.bufPrint(&buf, "{d}\n", .{v}) catch return;
    _ = std.os.linux.write(1, s.ptr, s.len);
}

fn lcg(count: i64, seed: i64) i64 {
    var n = count;
    var state = seed;
    while (n > 0) {
        state = (state *% 1103515245 +% 12345) & 2147483647;
        n -= 1;
    }
    return state;
}

pub fn main() void {
    printI64(lcg(50_000_000, 42));
}
