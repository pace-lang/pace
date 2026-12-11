import 'dart:isolate';

int runWorker(int workerId) {
  const totalTasks = 100000;
  const batch = 100;
  var acc = 0;
  for (var i = workerId * batch; i < totalTasks; i += batch * 8) {
    var localSum = 0;
    for (var j = 0; j < batch; j++) {
      localSum += (i + j) % 97;
    }
    acc += localSum;
  }
  return acc;
}

Future<void> main() async {
  final futures = List.generate(8, (id) => Isolate.run(() => runWorker(id)));
  final results = await Future.wait(futures);
  final sum = results.fold<int>(0, (a, b) => a + b);
  print(sum);
}
