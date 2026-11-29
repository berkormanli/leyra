<script lang="ts">
  import { goto } from "$app/navigation";
  import { onMount } from "svelte";
  import { authApi, ApiError } from "$lib/api";
  import { applyTokens, restoreSession } from "$lib/stores/session";

  let mode: "login" | "register" | "magic" = "login";
  let email = "";
  let password = "";
  let name = "";
  let error = "";
  let info = "";
  let devLink = "";
  let busy = false;

  const next = () => {
    const target = new URLSearchParams(location.search).get("next");
    return target && target.startsWith("/") && !target.startsWith("//") ? target : "/";
  };

  onMount(async () => {
    const state = await restoreSession();
    if (state.status === "authenticated") await goto(next(), { replaceState: true });
  });

  const submit = async () => {
    error = "";
    info = "";
    busy = true;
    try {
      if (mode === "magic") {
        const res = await authApi.magic(email);
        info = "Check your inbox for a sign-in link.";
        devLink = res.devLink ?? "";
        return;
      }
      const tokens = mode === "login" ? await authApi.login({ email, password }) : await authApi.register({ email, password, name: name || undefined });
      applyTokens(tokens);
      await goto(next());
    } catch (err) {
      error = err instanceof ApiError ? err.message : "Could not reach the server.";
    } finally {
      busy = false;
    }
  };
</script>

<svelte:head><title>Sign in · Leyra</title></svelte:head>

<main class="auth">
  <form class="card" on:submit|preventDefault={submit}>
    <div class="logo">L</div>
    <h1>{mode === "register" ? "Create your account" : "Sign in to Leyra"}</h1>
    <div class="tabs" role="tablist">
      <button type="button" role="tab" aria-selected={mode === "login"} class:active={mode === "login"} on:click={() => (mode = "login")}>Password</button>
      <button type="button" role="tab" aria-selected={mode === "magic"} class:active={mode === "magic"} on:click={() => (mode = "magic")}>Email link</button>
      <button type="button" role="tab" aria-selected={mode === "register"} class:active={mode === "register"} on:click={() => (mode = "register")}>Sign up</button>
    </div>
    {#if mode === "register"}
      <label>Name <input class="input" bind:value={name} autocomplete="name" /></label>
    {/if}
    <label>Email <input class="input" type="email" bind:value={email} required autocomplete="email" /></label>
    {#if mode !== "magic"}
      <label>
        Password
        <input class="input" type="password" bind:value={password} required minlength="8" autocomplete={mode === "login" ? "current-password" : "new-password"} />
      </label>
    {/if}
    {#if error}<p class="error-text" role="alert">{error}</p>{/if}
    {#if info}<p class="info">{info}</p>{/if}
    {#if devLink}<p class="faint dev">Development link: <a href={devLink}>open sign-in link</a></p>{/if}
    <button class="btn btn-primary submit" disabled={busy}>
      {busy ? "Please wait…" : mode === "login" ? "Sign in" : mode === "register" ? "Create account" : "Send sign-in link"}
    </button>
  </form>
</main>

<style>
  .auth {
    min-height: 100vh;
    display: grid;
    place-items: center;
    background: var(--bg-soft);
    padding: 24px;
  }
  .card {
    width: min(380px, 100%);
    background: var(--bg);
    border-radius: 12px;
    box-shadow: var(--shadow);
    padding: 28px;
    display: grid;
    gap: 12px;
  }
  .logo {
    width: 40px;
    height: 40px;
    border-radius: 10px;
    background: var(--text);
    color: var(--bg);
    font-weight: 800;
    font-size: 22px;
    display: grid;
    place-items: center;
  }
  h1 {
    font-size: 20px;
    margin: 0;
  }
  label {
    display: grid;
    gap: 4px;
    font-size: 13px;
    color: var(--text-soft);
  }
  .tabs {
    display: flex;
    gap: 4px;
    background: var(--bg-soft);
    border-radius: var(--radius);
    padding: 3px;
  }
  .tabs button {
    flex: 1;
    border: none;
    background: transparent;
    border-radius: 4px;
    padding: 4px;
    font-size: 13px;
    color: var(--text-soft);
  }
  .tabs button.active {
    background: var(--bg);
    color: var(--text);
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.1);
  }
  .submit {
    justify-content: center;
    padding: 8px;
  }
  .info {
    color: var(--success);
    margin: 0;
    font-size: 14px;
  }
  .dev {
    font-size: 12px;
    margin: 0;
  }
  .error-text {
    margin: 0;
    font-size: 14px;
  }
</style>
