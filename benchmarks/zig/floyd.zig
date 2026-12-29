const std = @import("std");

fn printI64(v: i64) void {
    var buf: [64]u8 = undefined;
    const s = std.fmt.bufPrint(&buf, "{d}\n", .{v}) catch return;
    _ = std.os.linux.write(1, s.ptr, s.len);
}

fn shorten(d: []i64, n: usize) void {
    for (0..n) |k| {
        for (0..n) |i| {
            const first = d[i * n + k];
            for (0..n) |j| {
                const through = first + d[k * n + j];
                if (through < d[i * n + j]) {
                    d[i * n + j] = through;
                }
            }
        }
    }
}

pub fn main() !void {
    const alloc = std.heap.page_allocator;
    const n: usize = 700;
    const total_cells = n * n;
    const d = try alloc.alloc(i64, total_cells);
    defer alloc.free(d);
    var state: i64 = 42;
    for (0..total_cells) |i| {
        state = (state *% 1103515245 +% 12345) & 2147483647;
        d[i] = @rem(state, 10000) + 1;
    }
    for (0..n) |i| d[i * n + i] = 0;
    shorten(d, n);
    var total: i64 = 0;
    for (d) |v| total += v;
    printI64(total);
}
