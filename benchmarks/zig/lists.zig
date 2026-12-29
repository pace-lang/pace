const std = @import("std");

fn printI64(v: i64) void {
    var buf: [64]u8 = undefined;
    const s = std.fmt.bufPrint(&buf, "{d}\n", .{v}) catch return;
    _ = std.os.linux.write(1, s.ptr, s.len);
}

pub fn main() !void {
    const alloc = std.heap.page_allocator;
    const n: usize = 1_000_000;
    var total: i64 = 0;
    var round: i64 = 0;
    while (round < 500) : (round += 1) {
        const values = try alloc.alloc(i64, n);
        defer alloc.free(values);
        for (0..n) |i| {
            values[i] = @rem(@as(i64, @intCast(i)) * 17 + round, 997);
        }
        var sum: i64 = 0;
        for (values) |v| sum += v;
        total += sum;
    }
    printI64(total);
}
