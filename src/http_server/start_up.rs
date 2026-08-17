use std::net::SocketAddr;
use std::sync::Arc;

use my_http_server::controllers::swagger::SwaggerMiddleware;
use my_http_server::MyHttpServer;

use crate::app::AppContext;

pub fn setup_server(app: &Arc<AppContext>) {
    let http_port = SocketAddr::from(([0, 0, 0, 0], app.settings.get_http_port()));

    println!("Starting HTTP server at Tcp({:?})", http_port);

    let mut http_server = MyHttpServer::new(http_port);

    let controllers = Arc::new(crate::http_server::controllers::builder::build(app));

    let swagger_middleware = Arc::new(SwaggerMiddleware::new(
        controllers.clone(),
        crate::app::APP_NAME.to_string(),
        crate::app::APP_VERSION.to_string(),
    ));

    http_server.add_middleware(swagger_middleware);
    http_server.add_middleware(controllers);

    // Registered last on purpose: the repository is mapped onto the root of the service, so this
    // one matches every path there is. Everything registered above it - `/api/...` and `/swagger`
    // - therefore shadows a file of the repository which would have had the same url.
    http_server.add_middleware(Arc::new(crate::http_server::AssetsMiddleware::new(
        app.clone(),
    )));

    http_server.start(app.states.clone(), my_logger::LOGGER.clone());
}
