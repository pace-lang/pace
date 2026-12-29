const std = @import("std");

fn printU64(v: u64) void {
    var buf: [64]u8 = undefined;
    const s = std.fmt.bufPrint(&buf, "{d}\n", .{v}) catch return;
    _ = std.os.linux.write(1, s.ptr, s.len);
}

fn sieve(n: usize) !u64 {
    const alloc = std.heap.page_allocator;
    const composite = try alloc.alloc(u8, n);
    defer alloc.free(composite);
    @memset(composite, 0);

    var p: usize = 2;
    while (p * p < n) : (p += 1) {
        if (composite[p] == 0) {
            var j = p * p;
            while (j < n) : (j += p) {
                composite[j] = 1;
            }
        }
    }
    var count: u64 = 0;
    var sum: u64 = 0;
    for (2..n) |i| {
        if (composite[i] == 0) {
            count += 1;
            sum += i;
        }
    }
    return count ^ sum;
}

pub fn main() !void {
    printU64(try sieve(50_000_000));
}
