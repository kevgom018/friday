`npm run build:phone`, in `apps/desktop`, puts the web app for paired phones in `app/` here, and
[build.rs](../build.rs) puts that inside `fridayd`. Git leaves it out. Without it, `fridayd` still builds and works; it
only has no app to give to a phone.
