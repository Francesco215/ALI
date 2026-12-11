# GitHub Pages

In the repository settings, open Pages and select GitHub Actions as the source. Copy website/ and .github/workflows/ali-pages.yml into the repository root, preserving other workflows. Commit them to the default branch. The Publish ALI website workflow builds and publishes only website/dist. It runs on subsequent changes to the site or workflow. You can also run it from the Actions tab on the default branch.

This workflow replaces any existing Pages site for this repository. Only one Pages deployment workflow should be active. No custom secrets are needed.

For a local build run npm ci and npm run build in website/ with Node 22.12 or later.
