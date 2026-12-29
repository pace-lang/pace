const std = @import("std");

fn printI64(v: i64) void {
    var buf: [64]u8 = undefined;
    const s = std.fmt.bufPrint(&buf, "{d}\n", .{v}) catch return;
    _ = std.os.linux.write(1, s.ptr, s.len);
}

fn steps(cx: f64, cy: f64, limit: i64) i64 {
    var x: f64 = 0.0;
    var y: f64 = 0.0;
    var n: i64 = 0;
    while (n < limit) : (n += 1) {
        const xx = x * x;
        const yy = y * y;
        if (xx + yy > 4.0) return n;
        y = 2.0 * x * y + cy;
        x = xx - yy + cx;
    }
    return n;
}

pub fn main() void {
    const size: i64 = 1200;
    var total: i64 = 0;
    var cy: f64 = -1.5;
    var row: i64 = 0;
    while (row < size) : (row += 1) {
        var cx: f64 = -2.0;
        var col: i64 = 0;
        while (col < size) : (col += 1) {
            total += steps(cx, cy, 400);
            cx += 0.0025;
        }
        cy += 0.0025;
    }
    printI64(total);
}
