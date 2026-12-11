(() => {
  const pending = new Map();
  let nextId = 0;

  window.camera = Object.freeze({
    request(command, payload = {}) {
      return new Promise((resolve, reject) => {
        const id = ++nextId;
        pending.set(id, { resolve, reject });
        try {
          window.webkit.messageHandlers.camera.postMessage(JSON.stringify({ id, command, payload }));
        } catch (error) {
          pending.delete(id);
          reject(error);
        }
      });
    },
  });

  window.cameraReply = (id, result) => {
    const request = pending.get(id);
    if (!request) return;
    pending.delete(id);
    if (Object.hasOwn(result, "error")) {
      request.reject(new Error(result.error));
    } else {
      request.resolve(result.value);
    }
  };
})();
