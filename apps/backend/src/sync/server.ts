import { config } from "../config";
import { logger } from "../logger";
import { registerSearchHooks } from "../modules/search/indexer";
import { startSyncJobs } from "../modules/jobs/scheduler";
import { createSyncServer } from "./ws";

/** Standalone sync service entry (compose service `sync`, port 3001). */
export const startSync = (port = config.syncPort) => {
  registerSearchHooks();
  const stopJobs = startSyncJobs();
  const sync = createSyncServer({ port });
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
