import { Elysia } from "elysia";
import { config } from "./config";
import { errorResponse, HttpError, json } from "./http";
import { logger } from "./logger";
import { registerRoutes } from "./routes";
import { registerSearchHooks } from "./modules/search/indexer";
import { startApiJobs } from "./modules/jobs/scheduler";
import { registerAutomationHooks } from "./modules/automations/service";
import { registerPluginHooks } from "./modules/plugins/service";
import { startSyncJobs } from "./modules/jobs/scheduler";
import { createSyncHandlers, type ConnData, type SyncHandlers } from "./sync/ws";
import { createWebHandler } from "./web";

const CORS_HEADERS = "authorization, content-type, x-leyra-client";
const CORS_METHODS = "GET, POST, PATCH, PUT, DELETE, OPTIONS";

const corsHeaders = (origin: string | null): Record<string, string> => {
  if (!origin || !config.corsOrigins.includes(origin)) return {};
  return {
    "access-control-allow-origin": origin,
    "access-control-allow-credentials": "true",
    "access-control-allow-headers": CORS_HEADERS,
    "access-control-allow-methods": CORS_METHODS,
    "access-control-max-age": "600",
    vary: "Origin"
  };
};

export const createApp = () => {
  const app = new Elysia({ name: "leyra-api" }).onError(({ error, code }) => {
    if (error instanceof HttpError) return errorResponse(error);
    if (code === "NOT_FOUND") return json({ error: "not_found", message: "route not found" }, 404);
    if (code === "PARSE") return json({ error: "bad_request", message: "malformed request body" }, 400);
    if (code === "VALIDATION") return json({ error: "bad_request", message: String((error as Error).message) }, 400);
    logger.error("unhandled error", { error: String(error), stack: (error as Error)?.stack });
    return json({ error: "internal", message: "internal server error" }, 500);
  });
  registerRoutes(app as unknown as Elysia);
  return app;
};

/**
 * Fetch handler wrapping the Elysia app with CORS (credentialed, allow-listed origins)
 * and structured request logging. With `webDir` it also serves the built SPA (see web.ts).
 */
export const createApiHandler = (app = createApp(), opts: { webDir?: string } = {}) => {
  const web = opts.webDir ? createWebHandler(opts.webDir) : null;
  return async (request: Request): Promise<Response> => {
    const started = performance.now();
    const origin = request.headers.get("origin");
    if (request.method === "OPTIONS") {
      return new Response(null, { status: 204, headers: corsHeaders(origin) });
    }
    let response: Response;
    try {
      response = (web && (await web(request))) || (await app.handle(request));
    } catch (err) {
      logger.error("request failed", { error: String(err) });
      response = json({ error: "internal", message: "internal server error" }, 500);
    }
    const headers = corsHeaders(origin);
    if (Object.keys(headers).length > 0) {
      response = new Response(response.body, { status: response.status, statusText: response.statusText, headers: response.headers });
      for (const [k, v] of Object.entries(headers)) response.headers.set(k, v);
    }
    if (config.logRequests) {
      const url = new URL(request.url);
      logger.info("request", { method: request.method, path: url.pathname, status: response.status, ms: Math.round(performance.now() - started) });
    }
    return response;
  };
};

export interface StartApiOptions {
  /** Also serve the sync WebSocket on this port at /sync (same rooms as the sync server using them). */
  sync?: SyncHandlers;
  /** Built SPA to serve (defaults to LEYRA_WEB_DIR). */
  webDir?: string;
}

export const startApi = (port = config.apiPort, opts: StartApiOptions = {}) => {
  registerSearchHooks();
  registerAutomationHooks();
  registerPluginHooks();
  const stopJobs = startApiJobs();
  const handler = createApiHandler(createApp(), { webDir: opts.webDir ?? config.webDir });
  const sync = opts.sync;
  const server = sync
    ? Bun.serve<ConnData>({
        port,
        fetch: (req, srv) => (new URL(req.url).pathname === "/sync" ? sync.fetch(req, srv) : handler(req)),
        websocket: sync.websocket
      })
    : Bun.serve({ port, fetch: handler });
  logger.info("api listening", { url: `http://${server.hostname}:${server.port}`, sync: Boolean(sync), web: opts.webDir ?? config.webDir ?? "" });
  return {
    server,
    stop: () => {
      stopJobs();
      server.stop(true);
    }
  };
};

if (import.meta.main) {
  // SYNC_ON_API: this process also hosts the sync WebSocket at /sync (one upstream behind the Pulsar
  // Hub gateway). Don't also run the separate sync service then, or route all clients to one of them.
  const syncHandlers = config.syncOnApi ? createSyncHandlers() : undefined;
  const stopSyncJobs = syncHandlers ? startSyncJobs() : undefined;
  const { stop } = startApi(config.apiPort, { sync: syncHandlers });
  const shutdown = async () => {
    stop();
    stopSyncJobs?.();
    await syncHandlers?.stop();
    process.exit(0);
  };
  process.on("SIGINT", shutdown);
  process.on("SIGTERM", shutdown);
}

export default createApp;
