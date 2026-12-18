<script lang="ts">
  import { onMount } from "svelte";
  import { goto } from "$app/navigation";
  import { authApi } from "$lib/api";
  import { applyTokens } from "$lib/stores/session";

  let error = "";

  onMount(async () => {
    const token = new URLSearchParams(location.search).get("token");
    if (!token) {
      error = "This sign-in link is incomplete.";
      return;
    }
    try {
      applyTokens(await authApi.verifyMagic(token));
      await goto("/", { replaceState: true });
    } catch (err) {
      error = (err as Error).message;
    }
  });
</script>

<main class="magic">
  {#if error}
    <p class="error-text">{error}</p>
    <a href="/login">Back to sign in</a>
  {:else}
    <p class="muted">Signing you in…</p>
  {/if}
</main>

<style>
  .magic {
    min-height: 100vh;
    display: grid;
    place-content: center;
    text-align: center;
  }
</style>
