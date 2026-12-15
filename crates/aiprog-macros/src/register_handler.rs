use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{Expr, LitStr, Path, Token, parse_macro_input};

pub fn register_handler_impl(input: TokenStream) -> TokenStream {
	let RegisterHandlerInput {
		registry,
		path,
		handler,
	} = parse_macro_input!(input as RegisterHandlerInput);

	let mut handler_struct = handler.clone();
	if let Some(handler_segment) = handler_struct.segments.last_mut() {
		let handler_ident = handler_segment.ident.clone();
		handler_segment.ident = format_ident!("__AiprogHandler_{}", handler_ident);
	} else {
		return syn::Error::new(proc_macro2::Span::call_site(), "handler path cannot be empty")
			.to_compile_error()
			.into();
	}

	let expanded = quote! {
		#registry.register_handler(#path, #handler_struct)
	};

	TokenStream::from(expanded)
}

struct RegisterHandlerInput {
	registry: Expr,
	path: LitStr,
	handler: Path,
}

impl syn::parse::Parse for RegisterHandlerInput {
	fn parse(input: syn::parse::ParseStream) -> syn::Result<Self> {
		let registry: Expr = input.parse()?;
		input.parse::<Token![,]>()?;
		let path: LitStr = input.parse()?;
		input.parse::<Token![,]>()?;
		let handler: Path = input.parse()?;

		if !input.is_empty() {
			return Err(input.error("unexpected extra tokens after handler path"));
		}

		Ok(RegisterHandlerInput {
			registry,
			path,
			handler,
		})
	}
}
