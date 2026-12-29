const std = @import("std");

fn printI64(v: i64) void {
    var buf: [64]u8 = undefined;
    const s = std.fmt.bufPrint(&buf, "{d}\n", .{v}) catch return;
    _ = std.os.linux.write(1, s.ptr, s.len);
}

fn place(full: i64, columns: i64, left: i64, right: i64) i64 {
    if (columns == full) return 1;
    var free = full & ~(columns | left | right);
    var found: i64 = 0;
    while (free != 0) {
        const bit = free & (0 -% free);
        free ^= bit;
        found += place(full, columns | bit, ((left | bit) << 1) & full, (right | bit) >> 1);
    }
    return found;
}

pub fn main() void {
    printI64(place(8191, 0, 0, 0));
}
