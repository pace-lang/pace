import java.util.concurrent.*;

public class Bench {
    record Task(long start, long count) {}

    public static void main(String[] args) throws Exception {
        @SuppressWarnings("unchecked")
        BlockingQueue<Task>[] queues = new BlockingQueue[8];
        Thread[] threads = new Thread[8];
        long[] results = new long[8];

        for (int w = 0; w < 8; w++) {
            final int id = w;
            final BlockingQueue<Task> q = new LinkedBlockingQueue<>();
            queues[w] = q;
            threads[w] = Thread.ofVirtual().start(() -> {
                long acc = 0;
                try {
                    while (true) {
                        Task t = q.take();
                        if (t.count() < 0) break;
                        long localSum = 0;
                        for (long i = 0; i < t.count(); i++) {
                            localSum += (t.start() + i) % 97;
                        }
                        acc += localSum;
                    }
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                }
                results[id] = acc;
            });
        }

        final long totalTasks = 100000;
        final long batch = 100;
        for (long i = 0; i < totalTasks; i += batch) {
            queues[(int) ((i / batch) % 8)].put(new Task(i, batch));
        }
        for (int w = 0; w < 8; w++) {
            queues[w].put(new Task(0, -1));
        }
        long sum = 0;
        for (int w = 0; w < 8; w++) {
            threads[w].join();
            sum += results[w];
        }
        System.out.println(sum);
    }
}
