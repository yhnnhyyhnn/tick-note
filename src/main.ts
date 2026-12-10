import { createApp } from "vue";
import App from "./App.vue";
import "./styles.css";

if (new URLSearchParams(window.location.search).get("surface") === "note") {
  document.documentElement.style.background = "transparent";
  document.body.style.background = "transparent";
  document.body.style.overflow = "hidden";
}

createApp(App).mount("#app");
