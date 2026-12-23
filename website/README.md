# NodRelio website

[View the public website](https://emachado9202.github.io/NodRelio/)

## Preview locally

Run these commands from this directory using Node.js 24 and Python 3.

```sh
npm ci
npm test
npm run build
python3 -m http.server 8080 --bind 127.0.0.1 --directory dist
```

Open [localhost](http://127.0.0.1:8080/). The static HTML contains the four package links, metadata, FAQs and structured data. The local build defaults to alpha 6. Voice calls appear only when the selected release is newer than alpha 6. To preview the current public packages, set `RELEASES_FILE` to a JSON file produced by `gh api repos/emachado9202/NodRelio/releases`.

## Deployment

The Publish website action builds the default branch on website changes, after a successful tagged build, or on manual dispatch. It uses the most recently published release with all four archives and SHA256SUMS. If no complete release exists, the action fails before deploying. Check the package names in build.mjs when changing package.sh.

The browser recommends a package locally. It sends no device hints to an analytics service. All four links work without JavaScript. The Three.js scene loads separately and falls back to preview.png for reduced motion, data saving or unavailable WebGL. When updating the illustration, refresh preview.png (1100 × 950 transparent) and social.png (1200 × 630) from the rendered scene. Test narrow viewports, keyboard navigation and both Mac chip choices.

Fonts and Three.js ship with their license files. The sitemap is available at [sitemap.xml](https://emachado9202.github.io/NodRelio/sitemap.xml).

For releases starting with alpha 5, the workflow copies the signed updates.json asset from the selected release into the site. The website never receives the signing key. Verify the feed after publishing.
