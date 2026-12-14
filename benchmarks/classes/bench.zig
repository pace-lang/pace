const std = @import("std");

const Person = struct {
    age: i64,
    weight: i64,

    pub fn getValue(self: Person) i64 {
        return self.age + self.weight;
    }
};

pub fn main() !void {
    var sum: i64 = 0;
    var i: i64 = 0;
    var n: i64 = 1000000;
    std.mem.doNotOptimizeAway(&n);
    while (i < n) : (i += 1) {
        var p = Person{ .age = i, .weight = i + 1 };
        std.mem.doNotOptimizeAway(&p);
        sum += p.getValue();
    }
    var buf: [64]u8 = undefined;
    const s = try std.fmt.bufPrint(&buf, "{d}\n", .{sum});
    try std.Io.File.stdout().writeStreamingAll(std.Io.Threaded.global_single_threaded.io(), s);
}
