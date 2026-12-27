import { WorkerRuntimeExecutor } from "./executor.js";
import type { MainToWorkerMessage, WorkerToMainMessage } from "./protocol.js";

interface WorkerScope {
  postMessage(message: WorkerToMainMessage, transfer?: Transferable[]): void;
  addEventListener(
    type: "message",
    listener: (event: MessageEvent<MainToWorkerMessage>) => void,
  ): void;
}

const workerScope = globalThis as unknown as WorkerScope;

const executor = new WorkerRuntimeExecutor((msg, transfer) => {
  if (transfer && transfer.length > 0) {
    workerScope.postMessage(msg, transfer);
  } else {
    workerScope.postMessage(msg, []);
  }
});

workerScope.addEventListener("message", (event) => {
  void executor.handleMessage(event.data);
});
