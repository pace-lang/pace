import 'dart:async';
import 'dart:isolate';

void workerMain(SendPort mainPort) {
  final inbox = ReceivePort();
  mainPort.send(inbox.sendPort);
  var acc = 0;
  inbox.listen((msg) {
    if (msg is List<int>) {
      final start = msg[0];
      final count = msg[1];
      var localSum = 0;
      for (var i = 0; i < count; i++) {
        localSum += (start + i) % 97;
      }
      acc += localSum;
    } else if (msg is SendPort) {
      msg.send(acc);
      inbox.close();
    }
  });
}

Future<void> main() async {
  const numWorkers = 8;
  const totalTasks = 100000;
  const batch = 100;

  final initPorts = <ReceivePort>[];
  final workerPorts = <SendPort>[];
  for (var w = 0; w < numWorkers; w++) {
    final rp = ReceivePort();
    initPorts.add(rp);
    await Isolate.spawn(workerMain, rp.sendPort);
  }
  for (var w = 0; w < numWorkers; w++) {
    workerPorts.add(await initPorts[w].first as SendPort);
    initPorts[w].close();
  }

  for (var i = 0; i < totalTasks; i += batch) {
    final w = (i ~/ batch) % numWorkers;
    workerPorts[w].send([i, batch]);
  }

  final replyPorts = <ReceivePort>[];
  for (var w = 0; w < numWorkers; w++) {
    final rp = ReceivePort();
    replyPorts.add(rp);
    workerPorts[w].send(rp.sendPort);
  }

  var sum = 0;
  for (var w = 0; w < numWorkers; w++) {
    sum += await replyPorts[w].first as int;
    replyPorts[w].close();
  }
  print(sum);
}
