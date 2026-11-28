# The research sandbox: what agents' run_python and run_command execute in.
# Point cadre at it with CADRE_SANDBOX=docker CADRE_SANDBOX_IMAGE=cadre-research-sandbox.
#   docker build -t cadre-research-sandbox deploy/sandbox
# Containers run with --network=none, --cap-drop=ALL, no-new-privileges and a
# read-only root, so everything an analysis needs must be in the image.
FROM python:3.12-slim
RUN pip install --no-cache-dir \
      numpy==2.* pandas==2.* polars==1.* pyarrow scipy statsmodels \
      matplotlib openpyxl tabulate \
 && useradd --uid 1000 --create-home analyst
USER analyst
WORKDIR /work
