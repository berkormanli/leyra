import { logger } from "../../logger";
import { filesService } from "../files/service";
import { docStore } from "../docs/store";

const HOUR = 60 * 60 * 1000;

const every = (name: string, ms: number, fn: () => Promise<unknown>) => {
  const run = () =>
    fn()
      .then((result) => logger.debug(`job ${name} done`, { result }))
      .catch((err) => logger.error(`job ${name} failed`, { error: String(err) }));
  const timer = setInterval(run, ms);
  timer.unref?.();
  return () => clearInterval(timer);
};

/** API-side scheduled jobs: orphaned upload cleanup (TECHNICAL_SOURCE_OF_TRUTH.md §8). */
export const startApiJobs = () => {
  const stops = [every("files.cleanup", HOUR, () => filesService.cleanupOrphans())];
  return () => stops.forEach((s) => s());
};

/** Sync-side scheduled jobs: delta compaction past the retention window (§5). */
export const startSyncJobs = () => {
  const stops = [every("deltas.compact", 6 * HOUR, () => docStore.compactAll())];
  return () => stops.forEach((s) => s());
};
