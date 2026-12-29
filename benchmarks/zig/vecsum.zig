const std = @import("std");

fn printI64(v: i64) void {
    var buf: [64]u8 = undefined;
    const s = std.fmt.bufPrint(&buf, "{d}\n", .{v}) catch return;
    _ = std.os.linux.write(1, s.ptr, s.len);
}

fn sumPasses(values: []const i64, passes: i64) i64 {
    var sum: i64 = 0;
    var pass: i64 = 0;
    while (pass < passes) : (pass += 1) {
        for (values) |v| {
            sum += v;
        }
    }
    return sum;
}

pub fn main() !void {
    const alloc = std.heap.page_allocator;
    const n: usize = 1_000_000;
    const values = try alloc.alloc(i64, n);
    defer alloc.free(values);
    for (0..n) |i| {
        values[i] = @rem(@as(i64, @intCast(i)) * 17 + 3, 997);
    }
    printI64(sumPasses(values, 500));
}
