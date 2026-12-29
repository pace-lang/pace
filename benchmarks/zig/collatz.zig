const std = @import("std");

fn printI64(v: i64) void {
    var buf: [64]u8 = undefined;
    const s = std.fmt.bufPrint(&buf, "{d}\n", .{v}) catch return;
    _ = std.os.linux.write(1, s.ptr, s.len);
}

fn collatzSteps(start: i64) i64 {
    var n = start;
    var steps: i64 = 0;
    while (n != 1) {
        if (@rem(n, 2) == 0) {
            n = @divTrunc(n, 2);
        } else {
            n = n * 3 + 1;
        }
        steps += 1;
    }
    return steps;
}

pub fn main() void {
    var total: i64 = 0;
    var i: i64 = 1;
    while (i <= 1_000_000) : (i += 1) {
        total += collatzSteps(i);
    }
    printI64(total);
}
