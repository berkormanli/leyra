import type { App } from "./context";
import { registerAuthRoutes } from "./auth";
import { registerPageRoutes } from "./pages";
import { registerSearchRoutes } from "./search";
import { registerFileRoutes } from "./files";
import { registerDatabaseRoutes } from "./databases";
import { registerWorkspaceRoutes } from "./workspaces";
import { registerHealthRoutes } from "./health";
import { registerAutomationRoutes } from "./automations";
import { registerPluginRoutes } from "./plugins";

export const registerRoutes = (app: App) => {
  registerHealthRoutes(app);
  registerAuthRoutes(app);
  registerWorkspaceRoutes(app);
  registerPageRoutes(app);
  registerDatabaseRoutes(app);
  registerFileRoutes(app);
  registerSearchRoutes(app);
  registerAutomationRoutes(app);
  registerPluginRoutes(app);
  return app;
};
