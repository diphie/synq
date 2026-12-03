/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        bg: "#0e0f12",
        surface: "#15171c",
        raised: "#1b1e24",
        line: "#262a32",
        ink: "#e6e8ec",
        mute: "#8a8f9a",
        accent: "#6ea8fe",
        ok: "#4cc38a",
        warn: "#e5a93d",
        bad: "#e5604d",
      },
      fontFamily: { sans: ['"Segoe UI Variable"', '"Segoe UI"', "system-ui", "sans-serif"] },
    },
  },
  plugins: [],
};
