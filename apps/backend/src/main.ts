import { logger } from "./logger";
import { startApi } from "./app";
import { startSync } from "./sync/server";

/** Development entry: runs the API (3000) and the sync server (3001) in one process. */
const api = startApi();
const sync = startSync();

const shutdown = async () => {
  logger.info("shutting down");
  api.stop();
  await sync.stop();
  process.exit(0);
};
process.on("SIGINT", shutdown);
process.on("SIGTERM", shutdown);
