"""One-time cleanup of explicitly reviewed historical push runs; no release or ref mutations."""
import json, os, pathlib, subprocess, sys
plan=json.loads(pathlib.Path("scripts/actions-cleanup-plan.json").read_text())
repo=os.environ["GITHUB_REPOSITORY"]
assert repo==plan["repository"]
current=int(os.environ["GITHUB_RUN_ID"])
protected=set(plan["protected"])|{current}
removed=0
skipped=0
errors=[]
def api(*args):
    return subprocess.run(["gh","api",*args],text=True,capture_output=True)
# Check the official release is still published before touching Actions.
r=api(f"repos/{repo}/releases/latest")
assert r.returncode==0,r.stderr
release=json.loads(r.stdout)
assert release["tag_name"]=="v0.3.6" and not release["draft"] and not release["prerelease"]
assert {"green-vita.vpk","green-vita.vpk.sha256"}.issubset({a["name"] for a in release["assets"]})
for item in plan["selected"]:
    n=item["id"]
    assert n not in protected
    path=f"repos/{repo}/actions/runs/{n}"
    r=api(path)
    if r.returncode:
        if "HTTP 404" in r.stderr: skipped+=1; continue
        errors.append((n,"read",r.stderr));continue
    x=json.loads(r.stdout)
    if x["status"]!="completed" or any(x.get(k)!=item[k] for k in ["head_sha","head_branch","conclusion","event"]):
        print("SKIP changed",n,flush=True);skipped+=1;continue
    if x["head_branch"] in ("main","master") or x["head_branch"].endswith(("-final","-final-publish")) or (x["conclusion"]=="success" and any(k in x["name"].lower() for k in ["publish","release","update greenvita","retire old"])):
        print("SKIP protected",n,flush=True);skipped+=1;continue
    r=api("-X","DELETE",path)
    if r.returncode:
        errors.append((n,"delete",r.stderr))
        if "HTTP 403" in r.stderr:break
    else:
        removed+=1
        print("DELETED",n,flush=True)
summary=f"Selected: {len(plan['selected'])}; deleted: {removed}; skipped: {skipped}; errors: {len(errors)}; protected snapshot runs: {len(plan['protected'])}"
print(summary,flush=True)
with open(os.environ["GITHUB_STEP_SUMMARY"],"a") as f:f.write(summary+"\n")
for e in errors:print(e,file=sys.stderr)
if errors:sys.exit(1)
