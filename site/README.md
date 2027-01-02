# GitFS site

From the repository root, preview the site at [localhost:1313](http://localhost:1313/) with `hugo server -s site`. The build reads the manual, package version and benchmark data from the same checkout.

```sh
python3 site/check.py
node --test site/*.test.mjs
hugo -s site --panicOnWarning
```

The Python check builds into a temporary directory. The last command builds the public files in `build/site`. Keep the top-level `404.html` and `_headers` in the output.

Pull requests that change the site, manual, benchmark inputs, `Cargo.toml`, root `README.md` or website workflow run the Node tests and Python check. The check builds the site with Hugo. Only `main` can publish to Cloudflare Pages.

The [CI workflow](../.github/workflows/ci.yml) checks the entire pull request. Changes to code or dependencies also run the Linux and macOS builds. After a merge, `main` skips those builds if the PR passed CI on the exact Git tree that landed. The check reads PR artifact names to verify the tree without downloading binaries.

Direct code pushes, changes to the tested tree and missing CI results trigger the full build matrix. Manual CI runs and `release:` pushes always build fresh artifacts.

## Check the user actions locally

The homepage, agent memory guide and template emit a browser event on an explicit action. Paste this listener into the browser console on the page you want to test.

```js
window.addEventListener('gitfs:action', event => console.log(event.detail))
```

| Page | Action names |
|---|---|
| Homepage | `open_memory_guide`, `home_install`, `demo_first_edit`, `demo_history` |
| Agent memory guide | `guide_install`, `guide_template` |
| Template | `template_download` |

The event detail contains only one of these strings. Opening the demo automatically emits nothing. The first edit counts once per page load. Download and installation clicks indicate intent, even if a download is cancelled or GitFS is never installed. The site stores no event log and has no analytics endpoint.

## After a deployment

- Confirm the [sitemap](https://gitfs.md/sitemap.xml) lists the guide, template and blog posts. Check that the [RSS feed](https://gitfs.md/blog/index.xml) contains the same articles as the blog.
- Check that an unknown path returns HTTP 404. Verify a legacy link such as [the snapshot guide](https://gitfs.md/docs/filesystem/#snapshots) still loads the right section.
- In the [agent memory guide](https://gitfs.md/docs/agent-memory/), check the SSH URL in the rendered command and try the template download.
- After four weeks, compare non-brand clicks and impressions by page in Search Console. Separate searches about persistent agent memory from searches about mounting Git repositories. Inspect indexing and canonical URLs before rewriting a page with few impressions.
