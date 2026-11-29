type Level = "debug" | "info" | "warn" | "error";

const write = (level: Level, msg: string, fields?: Record<string, unknown>) => {
  if (process.env.NODE_ENV === "test" && level !== "error") return;
  const line = JSON.stringify({ level, time: new Date().toISOString(), msg, ...fields });
  if (level === "error" || level === "warn") console.error(line);
  else console.log(line);
};

/** Structured JSON logger (TECHNICAL_SOURCE_OF_TRUTH.md §9 Logs/metrics). */
export const logger = {
  debug: (msg: string, fields?: Record<string, unknown>) => process.env.LOG_LEVEL === "debug" && write("debug", msg, fields),
  info: (msg: string, fields?: Record<string, unknown>) => write("info", msg, fields),
  warn: (msg: string, fields?: Record<string, unknown>) => write("warn", msg, fields),
  error: (msg: string, fields?: Record<string, unknown>) => write("error", msg, fields)
};
