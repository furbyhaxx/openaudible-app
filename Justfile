# Validate development artifacts and backlog links, including new files.
check-artifacts:
    python3 scripts/check_artifacts.py .

# Bundle the web build, including the worker that authenticates audio requests.
web-bundle out="target/web":
    bash scripts/web-bundle.sh {{out}}

# Preview the web build with live reload at the printed address.
web-dev:
    mkdir -p target/web
    cp web/oa-media-sw.js target/web/oa-media-sw.js
    cp web/oidc-callback.html target/web/oidc-callback.html
    hobel run -d web
