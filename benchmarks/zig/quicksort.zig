const std = @import("std");

fn printI64(v: i64) void {
    var buf: [64]u8 = undefined;
    const s = std.fmt.bufPrint(&buf, "{d}\n", .{v}) catch return;
    _ = std.os.linux.write(1, s.ptr, s.len);
}

fn quick(a: []i64, low0: usize, high0: usize) void {
    var low = low0;
    var high = high0;
    while (low < high) {
        const pivot = a[low + ((high - low) >> 1)];
        var i = low;
        var j = high;
        while (i <= j) {
            while (a[i] < pivot) i += 1;
            while (a[j] > pivot) j -= 1;
            if (i <= j) {
                const held = a[i];
                a[i] = a[j];
                a[j] = held;
                i += 1;
                if (j == 0) break;
                j -= 1;
            }
        }
        if (j < low + (high - i)) {
            if (low < j) quick(a, low, j);
            low = i;
        } else {
            if (i < high) quick(a, i, high);
            high = j;
        }
    }
}

pub fn main() !void {
    const alloc = std.heap.page_allocator;
    const n: usize = 2_000_000;
    const a = try alloc.alloc(i64, n);
    defer alloc.free(a);
    var state: i64 = 42;
    for (0..n) |i| {
        state = (state *% 1103515245 +% 12345) & 2147483647;
        a[i] = state;
    }
    quick(a, 0, n - 1);
    var checksum: i64 = 0;
    for (0..n) |i| {
        if (i > 0 and a[i - 1] > a[i]) std.os.linux.exit(2);
        checksum = (checksum *% 31 +% a[i]) & 2147483647;
    }
    printI64(checksum);
}
