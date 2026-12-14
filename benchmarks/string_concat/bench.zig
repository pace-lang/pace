const std = @import("std");
fn concat_test(allocator: std.mem.Allocator) ![]u8 {
    var s: std.ArrayList(u8) = .empty;
    defer s.deinit(allocator);
    var i: usize = 0;
    while (i < 10000) {
        try s.appendSlice(allocator, "a");
        i += 1;
    }
    return try s.toOwnedSlice(allocator);
}
pub fn main() !void {
    var arena = std.heap.ArenaAllocator.init(std.heap.page_allocator);
    defer arena.deinit();
    const result = try concat_test(arena.allocator());
    var buf: [64]u8 = undefined;
    const s = try std.fmt.bufPrint(&buf, "{d}\n", .{result.len});
    try std.Io.File.stdout().writeStreamingAll(std.Io.Threaded.global_single_threaded.io(), s);
}
