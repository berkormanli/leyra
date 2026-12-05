import { config } from "../config";
import { logger } from "../logger";
import { registerSearchHooks } from "../modules/search/indexer";
import { startSyncJobs } from "../modules/jobs/scheduler";
import { createSyncHandlers, createSyncServer, type SyncHandlers } from "./ws";

/** Standalone sync service entry (compose service `sync`, port 3001). Pass `handlers` to share rooms with the API port. */
export const startSync = (port = config.syncPort, handlers: SyncHandlers = createSyncHandlers()) => {
  registerSearchHooks();
  const stopJobs = startSyncJobs();
  const sync = createSyncServer({ port }, handlers);
  return {
    sync,
    stop: async () => {
      stopJobs();
      await sync.stop();
    }
  };
};

if (import.meta.main) {
  const { stop } = startSync();
  const shutdown = async () => {
    logger.info("sync shutting down; flushing snapshots");
    await stop();
    process.exit(0);
  };
  process.on("SIGINT", shutdown);
  process.on("SIGTERM", shutdown);
}
