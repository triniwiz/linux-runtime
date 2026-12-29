onmessage = (e) => {
  postMessage({ echo: e.data, length: strlen('from a worker') });
  if (e.data.last) close();
};
