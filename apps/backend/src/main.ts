import { logger } from "./logger";
import { startApi } from "./app";
import { startSync } from "./sync/server";
import { createSyncHandlers } from "./sync/ws";
import { config } from "./config";

/**
 * Development entry: runs the API (3000) and the sync server (3001) in one process. The API port
 * also serves the same sync rooms at /sync, so the web app (and the Pulsar Hub gateway) needs one
 * origin only; 3001 stays for clients that connect to the separate sync port.
 */
const syncHandlers = createSyncHandlers();
const api = startApi(config.apiPort, { sync: syncHandlers });
const sync = startSync(config.syncPort, syncHandlers);

const shutdown = async () => {
  logger.info("shutting down");
  api.stop();
  await sync.stop();
  process.exit(0);
};
process.on("SIGINT", shutdown);
process.on("SIGTERM", shutdown);
