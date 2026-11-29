<script lang="ts">
  import type { AwarenessState } from "@leyra/shared";
  import type { ConnectionStatus } from "$lib/editor/y-transport";

  export let peers: AwarenessState[] = [];
  export let status: ConnectionStatus = "connecting";

  $: unique = Array.from(new Map(peers.map((p) => [p.user.id, p])).values());
  const initials = (name: string) =>
    name
      .split(/[\s@._-]+/)
      .filter(Boolean)
      .slice(0, 2)
      .map((s) => s[0]?.toUpperCase())
      .join("") || "?";
  const LABELS: Record<ConnectionStatus, string> = { online: "Live", connecting: "Connecting…", offline: "Offline — changes saved locally", denied: "No sync access" };
</script>

<div class="presence">
  {#each unique.slice(0, 5) as peer (peer.user.id)}
    <span class="avatar" style="background:{peer.user.color}" title="{peer.user.name} is here">{initials(peer.user.name)}</span>
  {/each}
  {#if unique.length > 5}<span class="avatar more">+{unique.length - 5}</span>{/if}
  <span class="status {status}" title={LABELS[status]} data-testid="sync-status">
    <span class="led" />{status === "online" ? "Live" : status === "offline" ? "Offline" : status === "denied" ? "Read-only" : "…"}
  </span>
</div>

<style>
  .presence {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .avatar {
    width: 26px;
    height: 26px;
    border-radius: 50%;
    color: white;
    font-size: 11px;
    font-weight: 600;
    display: grid;
    place-items: center;
    border: 2px solid var(--bg);
    margin-left: -6px;
  }
  .avatar.more {
    background: var(--text-faint);
  }
  .status {
    display: inline-flex;
    gap: 5px;
    align-items: center;
    font-size: 12px;
    color: var(--text-soft);
    margin-left: 6px;
  }
  .led {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--text-faint);
  }
  .online .led {
    background: #2ecc71;
  }
  .offline .led {
    background: #e67e22;
  }
</style>
