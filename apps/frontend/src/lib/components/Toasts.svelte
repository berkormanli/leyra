<script lang="ts">
  import { toast, toasts } from "./toast";
</script>

<div class="toasts" aria-live="polite">
  {#each $toasts as t (t.id)}
    <button class="toast {t.kind}" on:click={() => toast.dismiss(t.id)}>{t.message}</button>
  {/each}
</div>

<style>
  .toasts {
    position: fixed;
    bottom: 16px;
    left: 50%;
    transform: translateX(-50%);
    display: flex;
    flex-direction: column;
    gap: 6px;
    z-index: 100;
  }
  .toast {
    border: none;
    background: #2f2f2f;
    color: white;
    border-radius: var(--radius);
    padding: 8px 14px;
    font-size: 14px;
    box-shadow: var(--shadow);
    max-width: 480px;
  }
  .toast.error {
    background: var(--danger);
  }
  .toast.success {
    background: var(--success);
  }
</style>
