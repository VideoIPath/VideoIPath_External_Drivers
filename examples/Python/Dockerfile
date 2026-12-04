FROM python:3.13-slim
WORKDIR /driver
RUN pip install --no-cache-dir websockets==15.0.1
COPY vip_external_driver_example.py .
USER 65532:65532
ENTRYPOINT ["python", "vip_external_driver_example.py"]
